use std::time::Instant;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::{
    config::RemoteMcpServerConfig,
    error::{AppError, AppResult},
    http_client::ProxyAwareHttpClient,
    models::{SearchType, UnifiedResult, UnifiedSearchRequest},
};

use super::{ProviderAdapter, ProviderResponse};

/// Generic remote MCP endpoint adapter.
///
/// Bridges Prism to any HTTP JSON-RPC (streamable-http compatible) MCP server:
/// - `execute` maps a unified search request onto a configured search tool
/// - `call_raw` passes through arbitrary tool invocations (keeps every tool)
pub struct RemoteMcpAdapter {
    config: RemoteMcpServerConfig,
    client: ProxyAwareHttpClient,
}

impl RemoteMcpAdapter {
    pub fn new(config: RemoteMcpServerConfig, client: ProxyAwareHttpClient) -> Self {
        Self { config, client }
    }

    /// 私有：发一条 JSON-RPC 请求（streamable-http / SSE 双兼容），返回完整响应 envelope。
    async fn post_rpc(&self, body: Value) -> AppResult<Value> {
        let mut builder = self
            .client
            .request(reqwest::Method::POST, &self.config.url)?
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .json(&body);
        for (key, value) in &self.config.headers {
            builder = builder.header(key, value);
        }

        let response = builder.send().await?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let text = response.text().await?;

        let payload: Value = if content_type.contains("text/event-stream") {
            parse_sse_json(&text)?
        } else {
            serde_json::from_str(&text).map_err(|_| {
                AppError::Http(format!(
                    "remote MCP {}: non-JSON response (http {status}): {}",
                    self.config.id,
                    text.chars().take(200).collect::<String>()
                ))
            })?
        };

        if !status.is_success() {
            let message = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("remote MCP returned error");
            return Err(AppError::Http(format!(
                "remote MCP {} http {status}: {message}",
                self.config.id
            )));
        }
        if let Some(error) = payload.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown JSON-RPC error");
            return Err(AppError::Http(format!(
                "remote MCP {} JSON-RPC error: {message}",
                self.config.id
            )));
        }
        Ok(payload)
    }

    /// Raw JSON-RPC tools/call passthrough. Returns the MCP `result` payload.
    pub async fn call_raw(&self, tool: &str, arguments: Value) -> AppResult<Value> {
        let payload = self
            .post_rpc(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": tool, "arguments": arguments}
            }))
            .await?;
        Ok(payload
            .get("result")
            .cloned()
            .unwrap_or_else(|| payload.clone()))
    }

    /// CHG-20261124: JSON-RPC `tools/list` 透传，供 Prism 把远程 MCP 的**原始工具定义**
    /// （name / description / inputSchema）挂进统一 `tools/list`，避免退化成 `remote_mcp_call` 黑盒。
    /// 实测 zhipu / socialdatax 端点支持无状态调用；上游若走 SSE 则由 `post_rpc` 统一解析。
    pub async fn list_tools(&self) -> AppResult<Vec<Value>> {
        let payload = self
            .post_rpc(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list",
                "params": {}
            }))
            .await?;
        Ok(payload
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// 展示名（用于工具描述前缀 `[title]`）。
    pub fn title(&self) -> &str {
        self.config
            .title
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(&self.config.id)
    }
}

#[async_trait]
impl ProviderAdapter for RemoteMcpAdapter {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn rpm(&self) -> f64 {
        self.config.rpm
    }

    fn supports(&self, search_type: &SearchType) -> bool {
        self.config.search_types.contains(search_type)
    }

    async fn execute(&self, request: &UnifiedSearchRequest) -> AppResult<ProviderResponse> {
        let started = Instant::now();
        let tool = self
            .config
            .search_tool
            .clone()
            .unwrap_or_else(|| "search".to_string());
        let mut arguments = serde_json::Map::new();
        if let Some(query_arg) = &self.config.query_arg {
            arguments.insert(query_arg.clone(), json!(request.query));
        }
        if let Some(limit_arg) = &self.config.limit_arg {
            arguments.insert(limit_arg.clone(), json!(request.options.normalized_limit()));
        }

        let raw = self.call_raw(&tool, Value::Object(arguments)).await?;
        let results = extract_results(self.id(), &raw).unwrap_or_else(|| {
            vec![super::normalize_result(
                self.id(),
                "remote-mcp",
                request.query.clone(),
                None,
                raw.to_string(),
                1.0,
                json!({"raw": raw, "tool": tool}),
            )]
        });

        Ok(ProviderResponse {
            provider_id: self.id().to_string(),
            results,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }
}

/// Extract a result list from a generic MCP response payload.
/// Handles `structuredContent`, `content[]` text/JSON blobs, and flat lists.
fn extract_results(provider_id: &str, payload: &Value) -> Option<Vec<UnifiedResult>> {
    let mut items: Vec<Value> = Vec::new();

    if let Some(structured) = payload.get("structuredContent") {
        items.extend(flatten_list(structured));
    }
    if items.is_empty() {
        for content in payload
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let text = content
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| content.get("content").and_then(Value::as_str))
                .unwrap_or_default();
            let parsed: Option<Value> = serde_json::from_str(text).ok();
            match parsed {
                Some(value) if value.is_object() || value.is_array() => {
                    items.extend(flatten_list(&value))
                }
                Some(_) => items.push(json!({
                    "title": text.chars().take(80).collect::<String>(),
                    "snippet": text,
                    "url": null
                })),
                None => items.push(json!({
                    "title": text.chars().take(80).collect::<String>(),
                    "snippet": text,
                    "url": null
                })),
            }
        }
    }
    if items.is_empty() {
        items.extend(flatten_list(payload));
    }

    let mut results = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        if let Some(object) = item.as_object() {
            let title =
                string_field(object, &["title", "name", "label", "headline", "tool_name"])
                    .unwrap_or_else(|| format!("{} result #{}", provider_id, index + 1));
            let url = string_field(object, &["url", "link", "href", "web_url", "source_url"]);
            let snippet = string_field(
                object,
                &["snippet", "summary", "description", "abstract", "content", "text"],
            )
            .unwrap_or_else(|| serde_json::Value::Object(object.clone()).to_string());
            results.push(super::normalize_result(
                provider_id,
                (index + 1).to_string(),
                title,
                url,
                snippet,
                1.0 - (index as f64 * 0.01),
                json!(object),
            ));
        }
    }
    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

fn flatten_list(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.clone(),
        Value::Object(object) => {
            for key in ["results", "data", "items", "list", "records", "links", "output", "rows"] {
                if let Some(candidate) = object.get(key) {
                    let flattened = flatten_list(candidate);
                    if !flattened.is_empty() {
                        return flattened;
                    }
                }
            }
            vec![value.clone()]
        }
        _ => vec![value.clone()],
    }
}

fn string_field(object: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str).map(str::to_string))
}

/// Parse the last `data:` payload of an SSE stream into JSON.
fn parse_sse_json(text: &str) -> AppResult<Value> {
    let mut last_data = String::new();
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if !data.is_empty() {
                last_data = data.to_string();
            }
        }
    }
    serde_json::from_str(&last_data).map_err(|error| {
        AppError::Http(format!(
            "remote MCP SSE parse failed: {error}; body={}",
            text.chars().take(200).collect::<String>()
        ))
    })
}
