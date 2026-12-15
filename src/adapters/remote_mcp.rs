use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::{
    config::RemoteMcpServerConfig,
    error::{AppError, AppResult},
    http_client::ProxyAwareHttpClient,
    models::{SearchType, UnifiedResult, UnifiedSearchRequest},
};

use super::{ProviderAdapter, ProviderResponse};

/// 上游远程 MCP 请求错误的显式分类（CHG-20261215-M0）。
///
/// 只有 [`RemoteRpcError::Transport`]（网络/超时/DNS/TLS/HTTP 5xx）允许触发
/// `fallback_url` 主备回退；[`RemoteRpcError::Application`] 表示主上游已给出明确
/// 的 HTTP 4xx 或 JSON-RPC 业务/ACL 响应（例如 `deny_profile` / `access denied`），
/// 必须原样返回给调用方，**禁止**误回退到备用地址（避免 ACL 错误被备用端放行，
/// 也避免日志里每秒刷 `falling back to fallback_url` 噪音）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRpcError {
    /// 可回退：连接失败、超时、DNS、TLS、读体中断、HTTP 5xx。
    Transport(String),
    /// 不可回退：HTTP 4xx / JSON-RPC 业务错误 / 协议解析失败。
    Application {
        status: Option<u16>,
        code: Option<i64>,
        message: String,
    },
}

impl RemoteRpcError {
    pub fn is_transport(&self) -> bool {
        matches!(self, Self::Transport(_))
    }

    /// 转成对外 `AppError`，保留既有错误串关键字（`http 401` / `http 404` /
    /// `session` / `Api key not found`），供会话自愈逻辑判定。
    pub fn into_app_error(self, provider_id: &str) -> AppError {
        match self {
            Self::Transport(message) => AppError::Http(format!(
                "remote MCP {provider_id} transport error: {message}"
            )),
            Self::Application {
                status: Some(status),
                message,
                ..
            } => AppError::Http(format!(
                "remote MCP {provider_id} http {status}: {message}"
            )),
            Self::Application {
                code: Some(code),
                message,
                ..
            } => AppError::Http(format!(
                "remote MCP {provider_id} JSON-RPC error ({code}): {message}"
            )),
            Self::Application { message, .. } => AppError::Http(format!(
                "remote MCP {provider_id} JSON-RPC error: {message}"
            )),
        }
    }
}

impl std::fmt::Display for RemoteRpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) => write!(f, "transport error: {message}"),
            Self::Application { status, code, message } => {
                if let Some(status) = status {
                    write!(f, "http {status}: {message}")
                } else if let Some(code) = code {
                    write!(f, "json-rpc error ({code}): {message}")
                } else {
                    write!(f, "json-rpc error: {message}")
                }
            }
        }
    }
}

/// Generic remote MCP endpoint adapter.
///
/// Bridges Prism to any HTTP JSON-RPC (streamable-http compatible) MCP server:
/// - `execute` maps a unified search request onto a configured search tool
/// - `call_raw` passes through arbitrary tool invocations (keeps every tool)
pub struct RemoteMcpAdapter {
    config: RemoteMcpServerConfig,
    client: ProxyAwareHttpClient,
    /// 主上游专用（可跳过 TLS 校验；仅当 danger_accept_invalid_certs=true 时构建）。
    primary_insecure_client: Option<reqwest::Client>,
    /// streamable-http 会话表（URL → `Mcp-Session-Id`）。
    /// 2026-12-15：智谱 `open.bigmodel.cn/api/mcp/*` 等端点在 `initialize` 后要求后续
    /// `tools/call` 带上 `Mcp-Session-Id`，否则返回 `-401 Api key not found`；
    /// 因此首次失败时自动 initialize 建会话并重试一次（无状态端点不受影响）。
    sessions: Arc<RwLock<HashMap<String, String>>>,
}

impl RemoteMcpAdapter {
    pub fn new(config: RemoteMcpServerConfig, client: ProxyAwareHttpClient) -> Self {
        let primary_insecure_client = if config.danger_accept_invalid_certs {
            reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .no_proxy()
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .ok()
        } else {
            None
        };
        Self {
            config,
            client,
            primary_insecure_client,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 私有：发一条 JSON-RPC 请求（streamable-http / SSE 双兼容），返回完整响应 envelope。
    /// CHG-20261215-M3：主上游（如 EasyTier 内网直连）失败时，自动回退到可选的 fallback_url（公网 HTTPS）。
    /// 2026-12-15：疑似缺少/过期 MCP 会话时，自动 create session 后重试一次。
    async fn post_rpc(&self, body: Value) -> AppResult<Value> {
        let method = body.get("method").and_then(Value::as_str).unwrap_or("");
        let mut retried = false;
        loop {
            let session = self.session_for(&self.config.url).await;
            let result = self.post_rpc_fallback(&body, session.as_deref()).await;
            match result {
                Ok(payload) => {
                    // 部分端点把“缺少会话/凭据”包在 HTTP 200 的 tools/call 结果里
                    // （智谱：`MCP error -401: Api key not found`），需要按内容判定后重建会话重试。
                    if !retried && method != "initialize" && Self::payload_needs_session(&payload) {
                        retried = true;
                        match self.ensure_session().await {
                            Ok(()) => continue,
                            Err(session_err) => {
                                tracing::warn!(
                                    provider = %self.config.id,
                                    error = %session_err,
                                    "remote MCP session init failed"
                                );
                            }
                        }
                    }
                    return Ok(payload);
                }
                Err(err) => {
                    if !retried && method != "initialize" && Self::needs_session(&err) {
                        retried = true;
                        match self.ensure_session().await {
                            Ok(()) => continue,
                            Err(session_err) => {
                                tracing::warn!(
                                    provider = %self.config.id,
                                    error = %session_err,
                                    "remote MCP session init failed"
                                );
                            }
                        }
                    }
                    return Err(err);
                }
            }
        }
    }

    fn payload_needs_session(payload: &Value) -> bool {
        let text = payload.to_string().to_ascii_lowercase();
        text.contains("api key not found")
            || text.contains("mcp error -401")
            || text.contains("invalid session")
            || text.contains("session not found")
            || text.contains("missing mcp-session-id")
    }

    fn needs_session(err: &AppError) -> bool {
        let msg = format!("{err}").to_ascii_lowercase();
        msg.contains("http 401")
            || msg.contains("api key not found")
            || msg.contains("session")
            || msg.contains("http 404")
    }

    async fn session_for(&self, url: &str) -> Option<String> {
        self.sessions.read().await.get(url).cloned()
    }

    /// 建立 streamable-http 会话：initialize → 记录 Mcp-Session-Id → notifications/initialized。
    async fn ensure_session(&self) -> AppResult<()> {
        let url = self.config.url.clone();
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "mcp-prism", "version": env!("CARGO_PKG_VERSION")}
            }
        });
        let (_, sid) = self
            .post_rpc_raw(&url, &init, None)
            .await
            .map_err(|err| err.into_app_error(&self.config.id))?;
        let Some(sid) = sid else {
            return Err(AppError::Http(format!(
                "remote MCP {}: initialize 未返回 Mcp-Session-Id",
                self.config.id
            )));
        };
        let initialized = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        if let Err(err) = self.post_rpc_raw(&url, &initialized, Some(&sid)).await {
            tracing::debug!(
                provider = %self.config.id,
                error = %err,
                "remote MCP notifications/initialized ignored error"
            );
        }
        self.sessions.write().await.insert(url, sid);
        Ok(())
    }

    async fn post_rpc_fallback(&self, body: &Value, session: Option<&str>) -> AppResult<Value> {
        match self.post_rpc_raw(&self.config.url, body, session).await {
            Ok((payload, _)) => Ok(payload),
            Err(primary_err) => {
                // 业务/ACL 错误（HTTP 4xx、JSON-RPC error）说明主上游活着且给出了
                // 明确语义，立即原样返回，绝不回退。
                if !primary_err.is_transport() {
                    return Err(primary_err.into_app_error(&self.config.id));
                }
                let fallback_url = self
                    .config
                    .fallback_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty());
                let Some(fallback_url) = fallback_url else {
                    return Err(primary_err.into_app_error(&self.config.id));
                };
                tracing::warn!(
                    provider = %self.config.id,
                    error = %primary_err,
                    "remote MCP primary transport failure; falling back to fallback_url"
                );
                match self.post_rpc_raw(fallback_url, body, None).await {
                    Ok((payload, _)) => Ok(payload),
                    Err(fallback_err) => {
                        if !fallback_err.is_transport() {
                            // 备用端给出了明确业务错误，原样返回。
                            return Err(fallback_err.into_app_error(&self.config.id));
                        }
                        Err(AppError::Http(format!(
                            "remote MCP {} primary failed ({primary_err}); fallback failed ({fallback_err})",
                            self.config.id
                        )))
                    }
                }
            }
        }
    }

    /// 私有：向指定 URL 发一条 JSON-RPC 请求（streamable-http / SSE 双兼容），
    /// 返回 (解析后的 JSON envelope, 响应头里的 Mcp-Session-Id)。
    async fn post_rpc_raw(
        &self,
        url: &str,
        body: &Value,
        session: Option<&str>,
    ) -> Result<(Value, Option<String>), RemoteRpcError> {
        let application_error = |status: Option<u16>, code: Option<i64>, message: String| {
            RemoteRpcError::Application {
                status,
                code,
                message,
            }
        };
        let mut builder = if url == self.config.url {
            if let Some(client) = &self.primary_insecure_client {
                client.request(reqwest::Method::POST, url)
            } else {
                self.client
                    .request(reqwest::Method::POST, url)
                    .map_err(|err| application_error(None, None, err.to_string()))?
            }
        } else {
            self.client
                .request(reqwest::Method::POST, url)
                .map_err(|err| application_error(None, None, err.to_string()))?
        }
        .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .json(body);
        for (key, value) in &self.config.headers {
            builder = builder.header(key, value);
        }
        if let Some(session) = session {
            builder = builder.header("mcp-session-id", session);
        }

        let response = builder.send().await.map_err(|err| {
            // 连接失败 / 超时 / DNS / TLS 等都属于传输层，可触发 fallback_url。
            RemoteRpcError::Transport(err.to_string())
        })?;
        let status = response.status();
        let session_id = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let text = response
            .text()
            .await
            .map_err(|err| RemoteRpcError::Transport(err.to_string()))?;

        // 通知类请求（如 notifications/initialized）可能返回空体或 202。
        if status.is_success() && text.trim().is_empty() {
            return Ok((Value::Null, session_id));
        }

        let parsed: Result<Value, String> = if content_type.contains("text/event-stream") {
            parse_sse_json(&text).map_err(|err| err.to_string())
        } else {
            serde_json::from_str(&text).map_err(|_| {
                format!(
                    "remote MCP {}: non-JSON response (http {status}): {}",
                    self.config.id,
                    text.chars().take(200).collect::<String>()
                )
            })
        };
        let payload: Value = match parsed {
            Ok(payload) => payload,
            Err(message) => {
                if status.is_server_error() {
                    // 5xx 且响应体不可解析：仍属上游故障，允许回退。
                    return Err(RemoteRpcError::Transport(format!("http {status}: {message}")));
                }
                let status_hint = if status.is_success() {
                    None
                } else {
                    Some(status.as_u16())
                };
                return Err(application_error(status_hint, None, message));
            }
        };

        if !status.is_success() {
            let message = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("remote MCP returned error")
                .to_string();
            let code = payload
                .pointer("/error/code")
                .and_then(Value::as_i64);
            if status.is_server_error() {
                return Err(RemoteRpcError::Transport(format!(
                    "http {status}: {message}"
                )));
            }
            return Err(application_error(Some(status.as_u16()), code, message));
        }
        if let Some(error) = payload.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown JSON-RPC error")
                .to_string();
            let code = error.get("code").and_then(Value::as_i64);
            return Err(application_error(None, code, message));
        }
        Ok((payload, session_id))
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
    /// 2026-12-15：会话需求由 `post_rpc` 统一处理（智谱 MCP 要求 initialize 后的 Mcp-Session-Id）。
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
