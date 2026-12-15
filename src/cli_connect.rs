//! `mcp-prism connect [client]` 与 `/api/v1/admin/connect-snippets` 的共享片段生成器
//! （CHG-20261215-M1 / ADR-2 / AC-4）。
//!
//! 目标：任意 MCP 客户端只要 **1 个 URL + 1 个 API Key** 即可接入 `/mcp`
//! （疑似 smart 模式默认 4 元工具 + 置顶热工具），不再复制 30+ 个 `/mcp/{id}` 条目。

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{
    config::AppConfig,
    error::{AppError, AppResult},
    tokens::{TokenStore, TokenView},
};

/// 片段客户端 id（稳定顺序）。
pub const CLIENT_IDS: [&str; 7] = [
    "openclaw-mcporter",
    "openclaw-json",
    "claude-code",
    "cursor",
    "codex",
    "cherry-studio",
    "antigravity",
];

/// 归一化 MCP 端点 URL（`host` 可带 scheme 或 `host:port`）。
pub fn mcp_endpoint_url(host: &str, port: u16) -> String {
    let host = host.trim().trim_end_matches('/');
    if host.starts_with("http://") || host.starts_with("https://") {
        if host.ends_with("/mcp") {
            return host.to_string();
        }
        return format!("{host}/mcp");
    }
    if host.contains(':') {
        format!("http://{host}/mcp")
    } else {
        format!("http://{host}:{port}/mcp")
    }
}

fn url_with_token(url: &str, token: &str) -> String {
    if token.starts_with('<') {
        return url.to_string();
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}token={token}")
}

fn compact_json(value: &Value) -> String {
    // 每个客户端片段保持紧凑（4 行左右），方便一键复制。
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string())
}

fn client_entry(id: &str, url: &str, token: &str) -> (String, String, String) {
    let auth = format!("Bearer {token}");
    match id {
        "openclaw-mcporter" => {
            let doc = json!({
                "mcpServers": {
                    "prism": {
                        "type": "streamable-http",
                        "url": url_with_token(url, token)
                    }
                }
            });
            (
                "OpenClaw (mcporter)".to_string(),
                "~/.openclaw/mcporter.json".to_string(),
                compact_json(&doc),
            )
        }
        "openclaw-json" => {
            let doc = json!({
                "mcp": {
                    "servers": {
                        "prism": {
                            "url": url_with_token(url, token),
                            "headers": { "Authorization": auth }
                        }
                    }
                }
            });
            (
                "OpenClaw (openclaw.json)".to_string(),
                "~/.openclaw/openclaw.json".to_string(),
                compact_json(&doc),
            )
        }
        "claude-code" => {
            let doc = json!({
                "mcpServers": {
                    "prism": {
                        "type": "http",
                        "url": url,
                        "headers": { "Authorization": auth }
                    }
                }
            });
            (
                "Claude Code".to_string(),
                ".mcp.json (project) or `claude mcp add --transport http prism <url> --header \"Authorization: Bearer <token>\"`".to_string(),
                compact_json(&doc),
            )
        }
        "cursor" => {
            let doc = json!({
                "mcpServers": {
                    "prism": {
                        "url": url,
                        "headers": { "Authorization": auth }
                    }
                }
            });
            (
                "Cursor".to_string(),
                "~/.cursor/mcp.json".to_string(),
                compact_json(&doc),
            )
        }
        "codex" => {
            let snippet = format!(
                "[mcp_servers.prism]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"{auth}\" }}\n"
            );
            (
                "Codex".to_string(),
                "~/.codex/config.toml".to_string(),
                snippet,
            )
        }
        "cherry-studio" => {
            let doc = json!({
                "mcpServers": {
                    "prism": {
                        "type": "streamableHttp",
                        "url": url,
                        "headers": { "Authorization": auth }
                    }
                }
            });
            (
                "Cherry Studio".to_string(),
                "Settings → MCP Servers → Add from JSON".to_string(),
                compact_json(&doc),
            )
        }
        "antigravity" => {
            let doc = json!({
                "mcpServers": {
                    "prism": {
                        "serverUrl": url,
                        "headers": { "Authorization": auth }
                    }
                }
            });
            (
                "Antigravity".to_string(),
                "~/.gemini/antigravity/mcp_config.json".to_string(),
                compact_json(&doc),
            )
        }
        _ => (
            id.to_string(),
            String::new(),
            format!(
                "url: {url}\nheaders:\n  Authorization: {auth}\n"
            ),
        ),
    }
}

/// 构造所有客户端片段（供 CLI 与 Web API 共用）。
pub fn build_connect_payload(
    host: &str,
    port: u16,
    token: &str,
    token_id: Option<&str>,
    exposure_mode: &str,
) -> Value {
    let url = mcp_endpoint_url(host, port);
    let mut clients = serde_json::Map::new();
    for id in CLIENT_IDS {
        let (label, file, snippet) = client_entry(id, &url, token);
        clients.insert(
            id.to_string(),
            json!({
                "label": label,
                "file": file,
                "snippet": snippet,
            }),
        );
    }
    json!({
        "base_url": url,
        "token_id": token_id,
        "mode": exposure_mode,
        "clients": Value::Object(clients),
    })
}

/// 解析客户端别名（供 CLI 选择单个客户端）。
pub fn resolve_client_alias(input: &str) -> AppResult<Vec<&'static str>> {
    let normalized = input.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" | "all" => Ok(CLIENT_IDS.to_vec()),
        "openclaw" | "openclaw-mcporter" | "mcporter" => Ok(vec!["openclaw-mcporter"]),
        "openclaw-json" => Ok(vec!["openclaw-json"]),
        "claude" | "claude-code" | "claudecode" => Ok(vec!["claude-code"]),
        "cursor" => Ok(vec!["cursor"]),
        "codex" => Ok(vec!["codex"]),
        "cherry" | "cherry-studio" | "cherrystudio" => Ok(vec!["cherry-studio"]),
        "antigravity" => Ok(vec!["antigravity"]),
        other => Err(AppError::Validation(format!(
            "unknown client `{other}` (expected one of: all, openclaw, openclaw-mcporter, openclaw-json, claude-code, cursor, codex, cherry-studio, antigravity)"
        ))),
    }
}

/// CLI `mcp-prism connect [client] [--token-id ...] [--host ...] [--port ...] [--json]`。
pub fn run(
    client: String,
    token_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    json_output: bool,
) -> AppResult<()> {
    let config = AppConfig::load()?;
    let store = TokenStore::load(&config.auth.tokens_file)?;
    let port = port.unwrap_or(config.server.port);
    let host = host.unwrap_or_else(|| "127.0.0.1".to_string());

    let views: Vec<TokenView> = store.list()?;
    let (token, resolved_id, mode) = if let Some(id) = token_id {
        let view = views
            .iter()
            .find(|view| view.id == id)
            .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
        if view.revoked {
            return Err(AppError::Validation(format!(
                "token {id} is revoked; create or rotate a token first"
            )));
        }
        let plaintext = store
            .plaintext_for(&id)?
            .ok_or_else(|| AppError::Validation(format!("plaintext missing for token {id}")))?;
        (plaintext, Some(id), view.profile.exposure_mode.as_str().to_string())
    } else if let Some(view) = views
        .iter()
        .find(|view| view.kind == "client" && !view.revoked)
    {
        let plaintext = store.plaintext_for(&view.id)?.unwrap_or_else(|| "<YOUR_API_KEY>".to_string());
        (
            plaintext,
            Some(view.id.clone()),
            view.profile.exposure_mode.as_str().to_string(),
        )
    } else {
        (
            "<YOUR_API_KEY>".to_string(),
            None,
            "full".to_string(),
        )
    };

    let selected = resolve_client_alias(&client)?;
    let payload = build_connect_payload(&host, port, &token, resolved_id.as_deref(), &mode);
    if json_output {
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    let clients = payload
        .get("clients")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    println!("Endpoint: {}", payload["base_url"].as_str().unwrap_or(""));
    println!(
        "Token:    {} (mode: {})",
        resolved_id
            .as_deref()
            .map(|id| format!("id={id}"))
            .unwrap_or_else(|| "placeholder".to_string()),
        mode
    );
    let mut map: HashMap<&str, &Value> = HashMap::new();
    for (id, entry) in &clients {
        map.insert(id.as_str(), entry);
    }
    for id in selected {
        let Some(entry) = map.get(id) else {
            continue;
        };
        println!();
        println!("── {} ({}) ──", entry["label"].as_str().unwrap_or(id), entry["file"].as_str().unwrap_or(""));
        println!("{}", entry["snippet"].as_str().unwrap_or(""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_url_normalization() {
        assert_eq!(mcp_endpoint_url("127.0.0.1", 8787), "http://127.0.0.1:8787/mcp");
        assert_eq!(
            mcp_endpoint_url("192.168.1.10", 8787),
            "http://192.168.1.10:8787/mcp"
        );
        assert_eq!(
            mcp_endpoint_url("http://example.internal:8787", 9999),
            "http://example.internal:8787/mcp"
        );
        assert_eq!(
            mcp_endpoint_url("192.168.1.20:9000", 9999),
            "http://192.168.1.20:9000/mcp"
        );
    }
}
