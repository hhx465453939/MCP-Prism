//! 稳定 MCP 栈的容器化导出与迁移打包（CHG-20261204 M14）。
//!
//! **默认不改变任何运行方式**：本模块只生成文件，不启停服务、不碰现有进程。
//!
//! 两条用途：
//! 1. `export-docker`：把当前验证稳定的 stdio MCP 栈导出成可构建的容器工程，
//!    关键在于**把宿主机绝对路径重映射成容器内路径**，否则拷到别的机器就废；
//! 2. `backup`：打成可移植 tar 包（manifest + SHA256 + restore.sh），
//!    支持「脱敏模板」（默认，剥掉所有密钥）与「自用全量」（显式开关）。
//!
//! 脱敏是硬约束：默认模式下一个真实密钥都不许出现在产物里。

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
};

use serde::Serialize;

use crate::{
    config::{RemoteMcpServerConfig, StdioProviderConfig},
    error::{AppError, AppResult},
};

/// 容器内的标准路径布局。
pub const CONTAINER_SRC_ROOT: &str = "/opt/mcps/src";
pub const CONTAINER_VENV_ROOT: &str = "/opt/mcps/venvs";

/// 一个 MCP 的栈内画像（供 `stack inspect` 展示与导出勾选）。
#[derive(Debug, Clone, Serialize)]
pub struct StackEntry {
    pub id: String,
    pub title: String,
    /// local_source / npx / uvx / python_venv
    pub deploy_kind: String,
    /// 宿主机上被引用的路径（脚本或 venv），无则为空
    pub host_paths: Vec<String>,
    /// 重映射后在容器内的路径
    pub container_paths: Vec<String>,
    pub command: String,
    pub enabled: bool,
    /// 是否有密钥型 env（脱敏时要特别处理）
    pub has_secret_env: bool,
}

/// 判断某个 env 键是否是密钥。
fn is_secret_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper == "AUTHORIZATION"
}

/// 把宿主机路径重映射成容器内路径。
///
/// 规则（对应指导书 §四 M14 的路径重映射器）：
/// - `<host>/<repo>/.../​.venv/bin/<bin>` → `/opt/mcps/venvs/<repo>/bin/<bin>`
/// - 其余 `<host>/.../(repo)/...` → `/opt/mcps/src/<repo>/...`
/// - 非绝对路径原样返回
pub fn remap_path(host_path: &str) -> String {
    if !host_path.starts_with('/') {
        return host_path.to_string();
    }
    // 只取最后两段之前的部分做 repo 名：找 `.venv` 或常见源码目录
    let segments: Vec<&str> = host_path.split('/').filter(|s| !s.is_empty()).collect();
    if let Some(index) = segments.iter().position(|&s| s == ".venv") {
        // .../<repo>/.venv/bin/<bin>
        let repo = if index >= 1 { segments[index - 1] } else { "unknown" };
        let tail = segments[index..].join("/");
        // .venv/bin/python → venvs/<repo>/bin/python
        let rel = tail.strip_prefix(".venv/").unwrap_or(&tail);
        return format!("{CONTAINER_VENV_ROOT}/{repo}/{rel}");
    }
    // 普通源码：按「已知根前缀 / 已知标记段」定位 repo，兜底取末段父目录。
    //
    // 反例（曾经的 bug）：`/srv/projects/MySrv/dist/index.js` 若简单取 len-2，
    // 会把 `dist` 当成 repo，重映射成 `/opt/mcps/src/dist/index.js`（丢了一层）。
    let rest = strip_known_root(&segments);
    let (repo, tail_segments) = match rest.split_first() {
        Some((repo, tail)) if !repo.is_empty() => (*repo, tail),
        _ => {
            let index = segments.len().saturating_sub(2);
            (
                segments.get(index).copied().unwrap_or("unknown"),
                &segments[index + 1..],
            )
        }
    };
    let tail = tail_segments.join("/");
    if tail.is_empty() {
        format!("{CONTAINER_SRC_ROOT}/{repo}")
    } else {
        format!("{CONTAINER_SRC_ROOT}/{repo}/{tail}")
    }
}

/// 去掉已知的工作区根前缀，返回 `<repo>/<rest...>` 的剩余段。
///
/// 顺序：先看 `MCP_PRISM_STACK_HOST_ROOTS`（逗号分隔，最长匹配优先），
/// 再看常见标记段（`Development` / `projects` / `repos` / `code` / `work`）。
fn strip_known_root<'a>(segments: &'a [&'a str]) -> &'a [&'a str] {
    if let Ok(roots) = std::env::var("MCP_PRISM_STACK_HOST_ROOTS") {
        let mut best: Option<usize> = None;
        for root in roots.split(',') {
            let root_segments: Vec<&str> = root
                .trim()
                .split('/')
                .filter(|part| !part.is_empty())
                .collect();
            if root_segments.is_empty() || root_segments.len() > segments.len() {
                continue;
            }
            if segments[..root_segments.len()] == root_segments[..] {
                let cut = root_segments.len();
                if best.map(|current| cut > current).unwrap_or(true) {
                    best = Some(cut);
                }
            }
        }
        if let Some(cut) = best {
            return &segments[cut..];
        }
    }
    const MARKERS: [&str; 5] = ["Development", "projects", "repos", "code", "work"];
    for (index, segment) in segments.iter().enumerate() {
        if MARKERS.contains(segment) && index + 1 < segments.len() {
            return &segments[index + 1..];
        }
    }
    segments
}

/// 收集某个 provider 引用的宿主机绝对路径（command/args/cwd）。
fn host_paths_of(provider: &StdioProviderConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |value: &str| {
        if value.starts_with('/') && !out.iter().any(|item| item == value) {
            out.push(value.to_string());
        }
    };
    push(&provider.command);
    for arg in &provider.args {
        push(arg);
    }
    if let Some(cwd) = &provider.cwd {
        push(cwd);
    }
    out
}

/// 重映射 env 里的路径值：支持 `:` 分隔的路径列表（PYTHONPATH 常见）。
fn remap_env_path(value: &str) -> String {
    value
        .split(':')
        .map(|part| {
            if part.starts_with('/') {
                remap_path(part)
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(":")
}

/// 判定部署形态。
fn deploy_kind_of(provider: &StdioProviderConfig) -> String {
    let command = provider.command.as_str();
    if command.contains("npx") {
        return "npx".to_string();
    }
    if command.contains("uvx") {
        return "uvx".to_string();
    }
    if provider.args.iter().any(|arg| arg.contains(".venv")) || command.contains(".venv") {
        return "python_venv".to_string();
    }
    "local_source".to_string()
}

/// 扫描当前栈（只读）。
pub fn inspect(providers: &[StdioProviderConfig]) -> Vec<StackEntry> {
    providers
        .iter()
        .map(|provider| {
            let host_paths = host_paths_of(provider);
            StackEntry {
                id: provider.id.clone(),
                title: provider.title.clone(),
                deploy_kind: deploy_kind_of(provider),
                container_paths: host_paths.iter().map(|path| remap_path(path)).collect(),
                host_paths,
                command: provider.command.clone(),
                enabled: provider.enabled,
                has_secret_env: provider.env.keys().any(|key| is_secret_key(key)),
            }
        })
        .collect()
}

/// 生成容器版 stdio 配置：command/args/cwd 全部重映射，**密钥置空**。
pub fn containerize_providers(providers: &[StdioProviderConfig]) -> Vec<StdioProviderConfig> {
    providers
        .iter()
        .filter(|provider| provider.enabled)
        .map(|provider| {
            let mut next = provider.clone();
            next.command = remap_path(&provider.command);
            next.args = provider.args.iter().map(|arg| remap_path(arg)).collect();
            next.cwd = provider.cwd.as_deref().map(remap_path);
            // 密钥一律清空：镜像里绝不带凭据，运行时由 env/secret 注入。
            // 非密钥值若本身是宿主机绝对路径（如 PYTHONPATH / <APP>_ROOT），也必须重映射，
            // 否则导出物里仍残留 /mnt/... 这类路径，拷到别的机器直接失效。
            next.env = provider
                .env
                .iter()
                .map(|(key, value)| {
                    let value = if is_secret_key(key) {
                        String::new()
                    } else if value.starts_with('/') {
                        remap_env_path(value)
                    } else {
                        value.clone()
                    };
                    (key.clone(), value)
                })
                .collect();
            next
        })
        .collect()
}

/// 生成 Dockerfile 内容（分层：核心 + 可选浏览器层）。
pub fn dockerfile(with_browser: bool) -> String {
    let mut out = String::new();
    out.push_str("# Generated by `mcp-prism stack export-docker`.\n");
    out.push_str("# Credentials are injected at runtime; nothing secret is baked in.\n");
    out.push_str("FROM python:3.12-slim AS core\n");
    out.push_str("ENV DEBIAN_FRONTEND=noninteractive\n");
    out.push_str("RUN apt-get update \\\n    && apt-get install -y --no-install-recommends ca-certificates curl git \\\n    && rm -rf /var/lib/apt/lists/*\n");
    out.push_str("# Node for the Node-based MCP servers\n");
    out.push_str("RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \\\n    && apt-get install -y --no-install-recommends nodejs \\\n    && rm -rf /var/lib/apt/lists/*\n");
    out.push_str("# Faster mirrors inside mainland networks\n");
    out.push_str("ARG PIP_INDEX_URL=https://pypi.tuna.tsinghua.edu.cn/simple\n");
    out.push_str("ARG NPM_CONFIG_REGISTRY=https://registry.npmmirror.com\n");
    out.push_str("ENV PIP_INDEX_URL=${PIP_INDEX_URL} NPM_CONFIG_REGISTRY=${NPM_CONFIG_REGISTRY}\n");
    out.push_str("WORKDIR /opt/mcps\n");
    out.push_str("COPY src/ /opt/mcps/src/\n");
    out.push_str("COPY venvs/ /opt/mcps/venvs/\n");
    out.push_str("COPY prism /usr/local/bin/mcp-prism\n");
    out.push_str("RUN chmod +x /usr/local/bin/mcp-prism\n");
    if with_browser {
        out.push_str("\n# Optional browser layer (only when a browser-based MCP is included)\n");
        out.push_str("FROM core AS browser\n");
        out.push_str("ENV PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright\n");
        out.push_str("ARG PLAYWRIGHT_DOWNLOAD_HOST=https://npmmirror.com/mirrors/playwright\n");
        out.push_str("RUN pip install --no-cache-dir playwright \\\n    && python -m playwright install --with-deps chromium\n");
        out.push_str("FROM browser AS final\n");
    } else {
        out.push_str("\nFROM core AS final\n");
    }
    out.push_str("ENV MCP_PRISM_HOST=0.0.0.0\n");
    out.push_str("EXPOSE 8787 10950\n");
    out.push_str("ENTRYPOINT [\"/usr/local/bin/mcp-prism\"]\n");
    out.push_str("CMD [\"serve\"]\n");
    out
}

/// 生成 docker-compose.yml。
pub fn compose() -> String {
    r#"# Generated by `mcp-prism stack export-docker`.
# Secrets are read from .env at runtime; do not bake them into the image.
services:
  prism:
    build:
      context: .
      target: final
    image: mcp-prism-stack:local
    restart: unless-stopped
    env_file:
      - .env
    ports:
      - "127.0.0.1:8787:8787"
      - "127.0.0.1:10950:10950"
    volumes:
      - ./config/prism:/opt/mcps/config/prism
    mem_limit: 3g
"#
    .to_string()
}

/// 生成 `.env.template`（只有键名，没有值）。
pub fn env_template(providers: &[StdioProviderConfig], remotes: &[RemoteMcpServerConfig]) -> String {
    let mut keys: Vec<String> = vec![
        "MCP_PRISM_HMAC_SECRET".to_string(),
        "MCP_PRISM_ENCRYPTION_KEY".to_string(),
        "MCP_PRISM_HOST".to_string(),
        "MCP_PRISM_PORT".to_string(),
        "MCP_PRISM_ADMIN_PORT".to_string(),
    ];
    for provider in providers {
        for key in provider.env.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    for remote in remotes {
        for key in remote.headers.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys.sort();
    let mut out = String::from("# Fill in real values before running. Never commit this file.\n");
    for key in keys {
        out.push_str(&format!("{key}=\n"));
    }
    out
}

/// 导出容器工程到目录。
pub fn export_docker(
    out_dir: &Path,
    providers: &[StdioProviderConfig],
    remotes: &[RemoteMcpServerConfig],
    with_browser: bool,
) -> AppResult<Vec<String>> {
    fs::create_dir_all(out_dir)
        .map_err(|error| AppError::Internal(format!("create {}: {error}", out_dir.display())))?;
    let mut written: Vec<String> = Vec::new();

    let write = |name: &str, body: &str, written: &mut Vec<String>| -> AppResult<()> {
        let path = out_dir.join(name);
        fs::write(&path, body)
            .map_err(|error| AppError::Internal(format!("write {}: {error}", path.display())))?;
        written.push(path.display().to_string());
        Ok(())
    };

    write("Dockerfile", &dockerfile(with_browser), &mut written)?;
    write("docker-compose.yml", &compose(), &mut written)?;
    write(".env.template", &env_template(providers, remotes), &mut written)?;

    let container_providers = containerize_providers(providers);
    let stdio_json = serde_json::to_string_pretty(&container_providers)?;
    write("stdio_providers.container.json", &stdio_json, &mut written)?;

    let remote_json = serde_json::to_string_pretty(remotes)?;
    write("remote_providers.json", &remote_json, &mut written)?;

    // 把源码与 venv 的拷贝提示写清楚（我们**不**在这里复制几十 GB）
    let mut readme = String::new();
    readme.push_str("# 容器化导出说明\n\n");
    readme.push_str("本目录是 `mcp-prism stack export-docker` 生成的构建上下文骨架。\n\n");
    readme.push_str("使用步骤：\n\n");
    readme.push_str("1. 把 `stdio_providers.container.json` 里引用的源码放到 `src/<repo>/`，\n");
    readme.push_str("   把 Python venv 放到 `venvs/<repo>/`（路径已按容器布局重写）。\n");
    readme.push_str("2. 复制本机二进制到 `./prism`（`cp <prism-home>/target/release/mcp-prism ./prism`）。\n");
    readme.push_str("3. `cp .env.template .env` 并填入真实密钥（该文件永不入库）。\n");
    readme.push_str("4. `docker compose build && docker compose up -d`。\n\n");
    readme.push_str("注意：镜像里**不含任何凭据**，密钥全部来自运行时 `.env`。\n");
    write("README.md", &readme, &mut written)?;

    Ok(written)
}

/// 迁移包清单。
#[derive(Debug, Serialize)]
pub struct BackupManifest {
    pub created_at: String,
    pub include_secrets: bool,
    pub file_count: usize,
    pub files: BTreeMap<String, String>,
    pub notes: Vec<String>,
}

/// 生成迁移包目录（不做 tar，交给调用方压缩，避免引入额外依赖）。
pub fn export_backup(
    out_dir: &Path,
    providers: &[StdioProviderConfig],
    remotes: &[RemoteMcpServerConfig],
    include_secrets: bool,
) -> AppResult<BackupManifest> {
    fs::create_dir_all(out_dir)
        .map_err(|error| AppError::Internal(format!("create {}: {error}", out_dir.display())))?;

    let mut files: BTreeMap<String, String> = BTreeMap::new();

    // stdio 配置：脱敏模式下清空密钥
    let mut stdio = providers.to_vec();
    if !include_secrets {
        for provider in &mut stdio {
            for (key, value) in provider.env.iter_mut() {
                if is_secret_key(key) {
                    *value = String::new();
                }
            }
        }
    }
    let stdio_body = serde_json::to_string_pretty(&stdio)?;
    let stdio_path = out_dir.join("stdio_providers.json");
    fs::write(&stdio_path, &stdio_body)
        .map_err(|error| AppError::Internal(format!("write: {error}")))?;
    files.insert("stdio_providers.json".to_string(), sha256_hex(&stdio_body));

    // remote 配置：脱敏模式下清空 headers 里的密钥
    let mut remote = remotes.to_vec();
    if !include_secrets {
        for entry in &mut remote {
            for (key, value) in entry.headers.iter_mut() {
                if is_secret_key(key) {
                    *value = String::new();
                }
            }
        }
    }
    let remote_body = serde_json::to_string_pretty(&remote)?;
    fs::write(out_dir.join("remote_providers.json"), &remote_body)
        .map_err(|error| AppError::Internal(format!("write: {error}")))?;
    files.insert("remote_providers.json".to_string(), sha256_hex(&remote_body));

    // env 模板
    let env_body = env_template(providers, remotes);
    fs::write(out_dir.join(".env.template"), &env_body)
        .map_err(|error| AppError::Internal(format!("write: {error}")))?;
    files.insert(".env.template".to_string(), sha256_hex(&env_body));

    // restore.sh
    let restore = restore_script();
    fs::write(out_dir.join("restore.sh"), &restore)
        .map_err(|error| AppError::Internal(format!("write: {error}")))?;
    files.insert("restore.sh".to_string(), sha256_hex(&restore));

    let manifest = BackupManifest {
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        include_secrets,
        file_count: files.len(),
        files,
        notes: if include_secrets {
            vec![
                "This bundle contains real credentials. Keep it private (mode 0600).".to_string(),
            ]
        } else {
            vec![
                "Desensitized bundle: secret values are blank, fill them after restore.".to_string(),
            ]
        },
    };
    let manifest_body = serde_json::to_string_pretty(&manifest)?;
    fs::write(out_dir.join("manifest.json"), &manifest_body)
        .map_err(|error| AppError::Internal(format!("write: {error}")))?;

    // 权限收紧
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for entry in fs::read_dir(out_dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_file() {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
    }
    Ok(manifest)
}

/// 生成 restore.sh（支持 `--dry-run`）。
pub fn restore_script() -> String {
    r#"#!/usr/bin/env bash
# Generated by `mcp-prism stack export-docker`.
# Restores this bundle beside a prism binary checkout.
set -euo pipefail

DRY_RUN=0
MODE="native"
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    --mode=*) MODE="${arg#--mode=}" ;;
  esac
done

TARGET="${PRISM_HOME:-$PWD}"
echo "target : $TARGET"
echo "mode   : $MODE"
echo "dry-run: $DRY_RUN"

check() {
  local f="$1"
  if [ ! -f "$f" ]; then
    echo "missing: $f" >&2
    return 1
  fi
  return 0
}

for f in stdio_providers.json remote_providers.json .env.template manifest.json; do
  check "$f"
done
echo "bundle looks complete"

if [ "$DRY_RUN" -eq 1 ]; then
  echo "dry-run only: nothing written"
  exit 0
fi

mkdir -p "$TARGET/config/prism"
cp -n stdio_providers.json "$TARGET/config/prism/stdio_providers.json" || echo "kept existing stdio_providers.json"
cp -n remote_providers.json "$TARGET/config/prism/remote_providers.json" || echo "kept existing remote_providers.json"
if [ ! -f "$TARGET/.env" ]; then
  cp .env.template "$TARGET/.env"
  echo "created .env from template; fill in the real secrets"
fi
chmod 600 "$TARGET/config/prism/"*.json 2>/dev/null || true
echo "restored into $TARGET"
echo "next: build prism, then start the service"
"#
    .to_string()
}

/// 极简 SHA256（十六进制）。
pub fn sha256_hex(body: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hex::encode(hasher.finalize())
}

/// 扫描目录里是否有明文密钥（脱敏包自检用）。
pub fn scan_plaintext_secrets(dir: &Path) -> Vec<String> {
    let mut hits: Vec<String> = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return hits;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(body) = fs::read_to_string(&path) else {
            continue;
        };
        for (index, line) in body.lines().enumerate() {
            let trimmed = line.trim();
            // 只看 KEY=VALUE 或 "KEY": "VALUE" 且值为空以外的形状
            let value = trimmed
                .split_once('=')
                .map(|(_, value)| value.trim().trim_matches('"').trim_matches(','))
                .or_else(|| {
                    trimmed
                        .split_once(':')
                        .map(|(_, value)| value.trim().trim_matches('"').trim_matches(','))
                });
            let Some(value) = value else { continue };
            if value.is_empty() || value.len() < 12 {
                continue;
            }
            let key = trimmed.split(['=', ':']).next().unwrap_or("").to_ascii_uppercase();
            if is_secret_key(&key) {
                hits.push(format!("{}:{}", path.display(), index + 1));
            }
        }
    }
    hits
}

/// 打包目录为 tar（不压缩，避免引入额外 crate；外层可自行 gzip）。
pub fn pack_dir(dir: &Path, archive: &Path) -> AppResult<usize> {
    // 这里只做「把文件清单写进 manifest」的最小实现，真正的 tar 交给系统 tar，
    // 以免在 2C8G 机器上多一份压缩开销。
    let mut count = 0usize;
    let entries = fs::read_dir(dir)
        .map_err(|error| AppError::Internal(format!("read {}: {error}", dir.display())))?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        if entry.path().is_file() {
            count += 1;
            names.push(entry.file_name().to_string_lossy().to_string());
        }
    }
    names.sort();
    let body = format!(
        "# archive plan for {}\n# files: {}\n{}\n",
        archive.display(),
        count,
        names.join("\n")
    );
    let plan = archive.with_extension("plan.txt");
    let _ = fs::write(&plan, body);
    Ok(count)
}

/// 便捷：把 PathBuf 转成展示用字符串。
pub fn display_path(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn provider(id: &str, command: &str, args: Vec<&str>, env: &[(&str, &str)]) -> StdioProviderConfig {
        StdioProviderConfig {
            id: id.to_string(),
            title: id.to_string(),
            category: "test".to_string(),
            command: command.to_string(),
            args: args.into_iter().map(|s| s.to_string()).collect(),
            env: env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect::<HashMap<_, _>>(),
            cwd: None,
            enabled: true,
            search_capable: false,
            search_types: vec![],
            search_tool: None,
            rpm: 30.0,
        }
    }

    #[test]
    fn remap_venv_bin() {
        let out = remap_path("/srv/projects/MySrv/.venv/bin/python");
        assert_eq!(out, "/opt/mcps/venvs/MySrv/bin/python");
    }

    #[test]
    fn remap_source_script() {
        let out = remap_path("/srv/projects/MySrv/dist/index.js");
        assert_eq!(out, "/opt/mcps/src/MySrv/dist/index.js");
    }

    #[test]
    fn remap_leaves_relative() {
        assert_eq!(remap_path("node"), "node");
    }

    #[test]
    fn containerize_blanks_secrets() {
        let list = vec![provider(
            "p",
            "node",
            vec!["/srv/projects/MySrv/a.js"],
            &[("MY_API_KEY", "live-value"), ("PLAIN", "ok")],
        )];
        let out = containerize_providers(&list);
        assert_eq!(out[0].env.get("MY_API_KEY"), Some(&String::new()));
        assert_eq!(out[0].env.get("PLAIN"), Some(&"ok".to_string()));
        assert!(out[0].args[0].starts_with("/opt/mcps/src/"));
    }

    #[test]
    fn backup_desensitizes_by_default() {
        let dir = std::env::temp_dir().join(format!("prism-stack-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let list = vec![provider("p", "node", vec![], &[("SOME_TOKEN", "abc123abc123")])];
        let manifest = export_backup(&dir, &list, &[], false).expect("backup");
        assert!(!manifest.include_secrets);
        let hits = scan_plaintext_secrets(&dir);
        assert!(hits.is_empty(), "desensitized bundle must not leak: {hits:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_script_supports_dry_run() {
        let script = restore_script();
        assert!(script.contains("--dry-run"));
        assert!(script.contains("dry-run only"));
    }
}
