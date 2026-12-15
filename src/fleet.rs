//! 舰队（消费方）配置登记与同步（CHG-20261204 M13）。
//!
//! 目标：换 Key 或新增 MCP 后，不再手改 N 份 `mcporter.json`。
//!
//! 安全流程（对应指导书场景 A）：
//! 1. `preview` 只算 diff，不动文件；
//! 2. `sync` 先给每个文件留 `*.bak.<ts>`，再原子替换（`0600`）；
//! 3. 替换后逐个探活，任一失败即从备份回滚；
//! 4. 配合轮换宽限期（M10）做到**零 401 过渡**：新 key 已生效、旧 key 还没死。
//!
//! 登记表本身是运行时配置（含实例私有路径），放 `config/prism/consumers.json`（`0600`、已 gitignore）。

use std::{fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// 一个消费方（某只虾 / 某台 CLI）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Consumer {
    /// 稳定标识，用来对应令牌 label（如 clawdata / daddy / judy / duckk / pi-agent / claude-code）
    pub id: String,
    /// 类型：mcporter（OpenClaw 实例）/ pi / claude
    pub kind: String,
    /// 配置文件绝对路径
    pub path: String,
    /// 探活用的容器名（host 网络实例用；为空表示不探活）
    #[serde(default)]
    pub container: Option<String>,
    /// 该消费方访问网关用的基地址（容器内通常是 127.0.0.1）
    #[serde(default)]
    pub base_url: Option<String>,
    /// 可选说明
    #[serde(default)]
    pub note: Option<String>,
}

/// 一次预览里单个条目的变更。
#[derive(Debug, Clone, Serialize)]
pub struct EntryDiff {
    pub server: String,
    pub before: String,
    pub after: String,
}

/// 单个消费方的 diff。
#[derive(Debug, Clone, Serialize)]
pub struct ConsumerDiff {
    pub id: String,
    pub path: String,
    pub changed: usize,
    pub entries: Vec<EntryDiff>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncOutcome {
    pub id: String,
    pub path: String,
    pub changed: usize,
    pub backup: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

pub fn consumers_path() -> PathBuf {
    let path = std::env::var("MCP_PRISM_CONSUMERS_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "config/prism/consumers.json".to_string());
    PathBuf::from(path)
}

/// 读取登记表；不存在时返回空（由调用方决定是否初始化）。
pub fn load_consumers() -> Vec<Consumer> {
    let Ok(raw) = fs::read_to_string(consumers_path()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<Consumer>>(&raw).unwrap_or_default()
}

pub fn save_consumers(consumers: &[Consumer]) -> AppResult<()> {
    write_json_0600(&consumers_path(), &serde_json::to_string_pretty(consumers)?)
}

/// 计算某个消费方文件的 diff（只读，不改文件）。
///
/// 规则：把 `mcpServers[*].url` 里的 `?token=` 换成该消费方**当前生效**的令牌；
/// 没有 `?token=` 的 URL 也会补上（便于新接入）。
pub fn diff_consumer(consumer: &Consumer, token: &str) -> ConsumerDiff {
    let path = Path::new(&consumer.path);
    let mut diff = ConsumerDiff {
        id: consumer.id.clone(),
        path: consumer.path.clone(),
        changed: 0,
        entries: Vec::new(),
        error: None,
    };
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) => {
            diff.error = Some(format!("read failed: {error}"));
            return diff;
        }
    };
    let mut doc: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(doc) => doc,
        Err(error) => {
            diff.error = Some(format!("parse failed: {error}"));
            return diff;
        }
    };

    let Some(servers) = doc.get_mut("mcpServers").and_then(|value| value.as_object_mut()) else {
        diff.error = Some("no mcpServers object".to_string());
        return diff;
    };
    for (name, entry) in servers.iter_mut() {
        let Some(url) = entry.get("url").and_then(|value| value.as_str()) else {
            continue;
        };
        let next = with_token(url, token);
        if next == url {
            continue;
        }
        diff.entries.push(EntryDiff {
            server: name.clone(),
            before: url.to_string(),
            after: next.clone(),
        });
        if let Some(slot) = entry.get_mut("url") {
            *slot = serde_json::Value::String(next);
        }
    }
    diff.changed = diff.entries.len();
    diff
}

/// 把 token 写进 URL（替换已有 `token=`，没有就追加）。
pub fn with_token(url: &str, token: &str) -> String {
    if token.is_empty() {
        return url.to_string();
    }
    // 已有 token 参数 → 原地替换
    if let Some(index) = url.find("token=") {
        let start = index + "token=".len();
        let rest = &url[start..];
        let end = rest.find('&').map(|offset| start + offset).unwrap_or(url.len());
        let mut out = String::with_capacity(url.len());
        out.push_str(&url[..start]);
        out.push_str(token);
        out.push_str(&url[end..]);
        return out;
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}token={token}")
}

/// 执行某个消费方的同步：备份 → 原子写 → 返回结果。
pub fn apply_consumer(consumer: &Consumer, token: &str) -> AppResult<SyncOutcome> {
    let path = Path::new(&consumer.path);
    let raw = fs::read_to_string(path)
        .map_err(|error| AppError::Internal(format!("read {}: {error}", consumer.path)))?;
    let mut doc: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| AppError::Internal(format!("parse {}: {error}", consumer.path)))?;

    let mut changed = 0usize;
    if let Some(servers) = doc.get_mut("mcpServers").and_then(|value| value.as_object_mut()) {
        for (_name, entry) in servers.iter_mut() {
            let Some(url) = entry.get("url").and_then(|value| value.as_str()) else {
                continue;
            };
            let next = with_token(url, token);
            if next == url {
                continue;
            }
            changed += 1;
            if let Some(slot) = entry.get_mut("url") {
                *slot = serde_json::Value::String(next);
            }
        }
    }

    if changed == 0 {
        return Ok(SyncOutcome {
            id: consumer.id.clone(),
            path: consumer.path.clone(),
            changed: 0,
            backup: None,
            ok: true,
            error: None,
        });
    }

    // 备份
    let stamp = crate::tokens::now_epoch();
    let backup = format!("{}.bak.fleet.{stamp}", consumer.path);
    fs::copy(path, &backup)
        .map_err(|error| AppError::Internal(format!("backup {}: {error}", consumer.path)))?;

    // 原子写
    let body = serde_json::to_string_pretty(&doc)?;
    if let Err(error) = write_json_0600(path, &body) {
        // 写失败：尽力还原
        let _ = fs::copy(&backup, path);
        return Err(error);
    }

    Ok(SyncOutcome {
        id: consumer.id.clone(),
        path: consumer.path.clone(),
        changed,
        backup: Some(backup),
        ok: true,
        error: None,
    })
}

fn write_json_0600(path: &Path, body: &str) -> AppResult<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| AppError::Internal(format!("create {}: {error}", parent.display())))?;
    }
    let temp = path.with_extension("json.tmp");
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|error| AppError::Internal(format!("open {}: {error}", temp.display())))?;
        file.write_all(body.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|error| AppError::Internal(format!("write {}: {error}", temp.display())))?;
    }
    fs::rename(&temp, path)
        .map_err(|error| AppError::Internal(format!("rename to {}: {error}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 从后端配置里挑出「每枚 client 令牌对应哪个消费方」：label 即 consumer.id。
pub fn token_by_consumer(
    tokens: &[crate::tokens::TokenView],
    consumer_id: &str,
) -> Option<String> {
    tokens
        .iter()
        .find(|row| row.label == consumer_id && !row.revoked)
        .map(|row| row.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_token_when_absent() {
        assert_eq!(
            with_token("http://127.0.0.1:8787/mcp/pubmed", "abc"),
            "http://127.0.0.1:8787/mcp/pubmed?token=abc"
        );
    }

    #[test]
    fn replace_existing_token() {
        assert_eq!(
            with_token("http://h:1/mcp?token=old", "new"),
            "http://h:1/mcp?token=new"
        );
        assert_eq!(
            with_token("http://h:1/mcp?token=old&x=1", "new"),
            "http://h:1/mcp?token=new&x=1"
        );
    }

    #[test]
    fn keep_other_query_params() {
        assert_eq!(
            with_token("http://h:1/mcp?x=1", "abc"),
            "http://h:1/mcp?x=1&token=abc"
        );
    }

    #[test]
    fn empty_token_keeps_url() {
        assert_eq!(with_token("http://h:1/mcp?token=x", ""), "http://h:1/mcp?token=x");
    }
}
