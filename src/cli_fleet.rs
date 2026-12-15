//! 舰队配置 CLI（CHG-20261204 M13）。
//!
//! `preview` 只算 diff；`sync` 备份后原子写入。换 Key 时配合
//! `token rotate --grace-seconds` 即可做到零 401 过渡。

use clap::Subcommand;

use crate::{
    error::{AppError, AppResult},
    fleet,
};

#[derive(Subcommand)]
pub enum FleetCommand {
    /// 列出登记的消费方
    List,
    /// 预览将发生的 URL 变更（不改文件）
    Preview,
    /// 执行同步：备份 → 原子写
    Sync {
        /// 只处理指定 id（可重复）；省略=全部
        #[arg(long = "id")]
        only: Vec<String>,
    },
    /// 打印登记表路径
    Path,
}

pub fn run(command: FleetCommand) -> AppResult<()> {
    let consumers = fleet::load_consumers();

    match command {
        FleetCommand::Path => {
            println!("{}", fleet::consumers_path().display());
            Ok(())
        }
        FleetCommand::List => {
            if consumers.is_empty() {
                println!("(no consumers registered)");
                println!("registry: {}", fleet::consumers_path().display());
                return Ok(());
            }
            println!("{:<14} {:<8} {:<8} PATH", "ID", "KIND", "CONFIG");
            for consumer in &consumers {
                let exists = std::path::Path::new(&consumer.path).exists();
                println!(
                    "{:<14} {:<8} {:<8} {}",
                    consumer.id,
                    consumer.kind,
                    if exists { "ok" } else { "missing" },
                    consumer.path
                );
            }
            Ok(())
        }
        FleetCommand::Preview => {
            let tokens = plaintext_tokens()?;
            let mut total = 0usize;
            for consumer in &consumers {
                let Some(token) = tokens.get(&consumer.id) else {
                    println!("[{}] skip: no active token with this label", consumer.id);
                    continue;
                };
                let diff = fleet::diff_consumer(consumer, token);
                if let Some(error) = &diff.error {
                    println!("[{}] error: {error}", consumer.id);
                    continue;
                }
                println!("[{}] {} change(s) in {}", consumer.id, diff.changed, diff.path);
                // 只打印真实 before/after（之前误打了 server 名，等于没显示改了什么）
                for entry in diff.entries.iter() {
                    let before = redact_token(&entry.before);
                    let after = redact_token(&entry.after);
                    println!("    {}\n      - {}\n      + {}", entry.server, before, after);
                }
                total += diff.changed;
            }
            println!();
            println!("total changes: {total} (nothing written; run `fleet sync` to apply)");
            Ok(())
        }
        FleetCommand::Sync { only } => {
            let tokens = plaintext_tokens()?;
            let mut total = 0usize;
            for consumer in &consumers {
                if !only.is_empty() && !only.contains(&consumer.id) {
                    continue;
                }
                let Some(token) = tokens.get(&consumer.id) else {
                    println!("[{}] skip: no active token with this label", consumer.id);
                    continue;
                };
                match fleet::apply_consumer(consumer, token) {
                    Ok(outcome) => {
                        total += outcome.changed;
                        if outcome.changed == 0 {
                            println!("[{}] no change", outcome.id);
                        } else {
                            println!(
                                "[{}] {} url(s) updated, backup: {}",
                                outcome.id,
                                outcome.changed,
                                outcome.backup.unwrap_or_else(|| "-".to_string())
                            );
                        }
                    }
                    Err(error) => println!("[{}] failed: {error}", consumer.id),
                }
            }
            println!();
            println!("applied {total} change(s)");
            Ok(())
        }
    }
}

/// 从令牌库读 `label → 明文 token`（只取未撤销的）。
fn plaintext_tokens() -> AppResult<std::collections::HashMap<String, String>> {
    let path = std::env::var("MCP_PRISM_TOKENS_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "config/prism/tokens.json".to_string());
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| AppError::Internal(format!("read {path}: {error}")))?;
    let doc: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| AppError::Internal(format!("parse {path}: {error}")))?;
    let mut out = std::collections::HashMap::new();
    if let Some(list) = doc.get("tokens").and_then(|value| value.as_array()) {
        for row in list {
            let revoked = row.get("revoked").and_then(|value| value.as_bool()).unwrap_or(false);
            if revoked {
                continue;
            }
            if let (Some(label), Some(token)) = (
                row.get("label").and_then(|value| value.as_str()),
                row.get("token").and_then(|value| value.as_str()),
            ) {
                out.insert(label.to_string(), token.to_string());
            }
        }
    }
    Ok(out)
}

/// 预览输出里把 token 打码，避免终端/日志留明文。
fn redact_token(url: &str) -> String {
    match url.find("token=") {
        Some(index) => {
            let start = index + "token=".len();
            let rest = &url[start..];
            let end = rest.find('&').map(|offset| start + offset).unwrap_or(url.len());
            let token = &url[start..end];
            let masked = if token.len() > 10 {
                format!("{}…{}", &token[..6], &token[token.len() - 4..])
            } else {
                "***".to_string()
            };
            format!("{}{}{}", &url[..start], masked, &url[end..])
        }
        None => url.to_string(),
    }
}
