use std::{collections::HashMap, convert::Infallible, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{
        Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{
        Html, IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use chrono::{SecondsFormat, Utc};
use futures::{StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{RwLock, mpsc},
};
use tokio_stream::wrappers::ReceiverStream;

use crate::{
    adapters::StdioMcpRegistry,
    auth::{RevocationRegistry, SecretCipher, WrappedApiKeyClaims, WrappedApiKeyService},
    config::AppConfig,
    embedded,
    error::{AppError, AppResult},
    mcp::{
        JsonRpcRequest, JsonRpcResponse, capability_summary_resource_list,
        capability_summary_resource_read, initialize_instructions, tool_definitions,
    },
    models::{HealthSnapshot, UnifiedSearchRequest},
    service::SearchService,
};

#[derive(Clone)]
pub struct AppRuntime {
    pub config: AppConfig,
    pub service: SearchService,
    pub wrapped_keys: WrappedApiKeyService,
    #[allow(dead_code)]
    pub secret_cipher: SecretCipher,
    /// stdio 型 MCP provider 聚合（透传工具），由 from_config 后 `init` 异步拉起。
    pub stdio: StdioMcpRegistry,
}

impl AppRuntime {
    pub fn from_config(config: AppConfig) -> AppResult<Self> {
        // CHG-20260925 BUG-4: 先建 stdio registry 再传给 SearchService——
        // Arc 共享，`stdio.init()` 拉起的 client 对 stdio 搜索适配器可见。
        let stdio = StdioMcpRegistry::empty();
        Ok(Self {
            service: SearchService::new(&config, &stdio)?,
            wrapped_keys: WrappedApiKeyService::new(config.auth.hmac_secret.clone()),
            secret_cipher: SecretCipher::new(&config.auth.encryption_key),
            stdio,
            config,
        })
    }
}

pub type SharedRuntime = Arc<RwLock<AppRuntime>>;

#[derive(Default)]
struct SseSessionHub {
    sessions: RwLock<HashMap<String, mpsc::Sender<JsonRpcResponse>>>,
}

impl SseSessionHub {
    async fn create_session(&self) -> (String, mpsc::Receiver<JsonRpcResponse>) {
        let id = uuid::Uuid::new_v4().to_string();
        let (sender, receiver) = mpsc::channel(16);
        self.sessions.write().await.insert(id.clone(), sender);
        (id, receiver)
    }

    async fn count(&self) -> usize {
        self.sessions.read().await.len()
    }

    async fn send(&self, session_id: &str, response: JsonRpcResponse) -> AppResult<()> {
        let sender = self
            .sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppError::Validation(format!("unknown SSE session: {session_id}")))?;
        sender
            .send(response)
            .await
            .map_err(|_| AppError::Internal("failed to send SSE response".to_string()))
    }
}

#[derive(Clone)]
struct AppState {
    runtime: SharedRuntime,
    revocations: Arc<RevocationRegistry>,
    sse_hub: Arc<SseSessionHub>,
}

type SharedState = Arc<AppState>;

pub async fn serve(config: AppConfig) -> AppResult<()> {
    let addr = format!("{}:{}", config.server.host, config.server.port)
        .parse::<SocketAddr>()
        .map_err(|err| AppError::Config(err.to_string()))?;
    // CHG-20261126: 端口先 bind、再初始化 provider。
    // 初始化约 60~90s（16 个 stdio 串行握手 + 21 个远程 tools/list）；若端口未监听，
    // 客户端（pi / openclaw）启动瞬间即拿到 ECONNREFUSED，表现为 `mcp-prism: failed: fetch failed`。
    // 提前 bind 后，初始化期间的连接在内核 listen backlog 排队，初始化完成由 axum::serve 接续处理。
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;

    // 管理面板双地址绑定（ADR-05）：同一 build_router 语义同时服务两个端口，
    // 面板端口与 MCP/API 端口共享进程内同一运行时（reload 等状态变更即时可见）。
    let admin_listener = if config.server.admin_port > 0 {
        let admin_addr = format!("{}:{}", config.server.host, config.server.admin_port)
            .parse::<SocketAddr>()
            .map_err(|err| AppError::Config(err.to_string()))?;
        Some((
            admin_addr,
            tokio::net::TcpListener::bind(admin_addr)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?,
        ))
    } else {
        None
    };

    let app_runtime = AppRuntime::from_config(config.clone())?;
    app_runtime.stdio.init(&config).await; // 拉起 stdio 型 MCP provider（透传工具）
    app_runtime.service.init_remote_tools().await; // CHG-20261124: 索引远程 MCP 工具（tools/list 保真）
    let runtime: SharedRuntime = Arc::new(RwLock::new(app_runtime));
    let state = Arc::new(AppState {
        runtime,
        revocations: Arc::new(RevocationRegistry::new()),
        sse_hub: Arc::new(SseSessionHub::default()),
    });
    let app = build_router(state);

    if let Some((admin_addr, admin_listener)) = admin_listener {
        let admin_app = app.clone();
        tracing::info!(
            host = %config.server.host,
            port = admin_addr.port(),
            "mcp-prism admin console listening"
        );
        tokio::spawn(async move {
            if let Err(error) = axum::serve(admin_listener, admin_app).await {
                tracing::error!("admin console server error: {error}");
            }
        });
    }

    tracing::info!(host = %config.server.host, port = config.server.port, "mcp-prism server listening");
    axum::serve(listener, app)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))
}

pub async fn run_stdio(mut config: AppConfig) -> AppResult<()> {
    if config.auth.trust_stdio_transport {
        config.auth.require_client_key = false;
    }
    let runtime = AppRuntime::from_config(config.clone())?;
    runtime.stdio.init(&config).await; // 拉起 stdio 型 MCP provider（透传工具）
    runtime.service.init_remote_tools().await; // CHG-20261124: 索引远程 MCP 工具（tools/list 保真）
    let revocations = RevocationRegistry::new();
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?
    {
        if line.trim().is_empty() {
            continue;
        }
        let request = match serde_json::from_str::<JsonRpcRequest>(&line) {
            Ok(request) => request,
            Err(error) => {
                let response = JsonRpcResponse::err(None, -32700, error.to_string());
                stdout
                    .write_all(format!("{}\n", serde_json::to_string(&response)?).as_bytes())
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;
                continue;
            }
        };

        if let Some(response) =
            process_jsonrpc_request(&runtime, &revocations, request, None, None).await?
        {
            stdout
                .write_all(format!("{}\n", serde_json::to_string(&response)?).as_bytes())
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            stdout
                .flush()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
        }
    }

    Ok(())
}

fn build_router(state: SharedState) -> Router {
    Router::new()
        .route("/", get(spa_index))
        .route("/assets/{*path}", get(spa_asset))
        .route("/favicon.svg", get(spa_favicon))
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/api/v1/providers", get(providers))
        .route(
            "/api/v1/providers/{provider_id}/search",
            post(provider_search),
        )
        .route("/api/v1/search", post(search))
        .route("/api/v1/admin/wrapped-keys", post(issue_wrapped_key))
        .route(
            "/api/v1/admin/wrapped-keys/revoke",
            post(revoke_wrapped_key),
        )
        .route(
            "/api/v1/admin/wrapped-keys/rotate",
            post(rotate_wrapped_key),
        )
        .route("/api/v1/admin/cache/prewarm", post(cache_prewarm))
        .route("/api/v1/admin/cache/invalidate", post(cache_invalidate))
        .route("/api/v1/admin/config/reload", post(reload_config))
        // 管理面板只读汇总端点（ADR-03）：全部 GET，不做状态变更
        .route("/api/v1/admin/overview", get(admin_overview))
        .route("/api/v1/admin/stdio", get(admin_stdio))
        .route("/api/v1/admin/stdio/{id}/tools", get(admin_stdio_tools))
        .route("/api/v1/admin/tools", get(admin_tools))
        .route("/api/v1/admin/config", get(admin_config))
        .route("/api/v1/admin/metrics", get(admin_metrics))
        .route("/api/v1/admin/keys", get(admin_keys))
        .route("/api/v1/admin/cache", get(admin_cache))
        .route("/mcp", post(mcp_endpoint))
        // CHG-20261124 AC-9：按 provider 划分的作用域端点。openclaw 的寻址口径是
        // `server → tool`（工具名不带命名空间），收敛到单一 `/mcp` 会让全部工具改名。
        // 静态段路由（/mcp/ws、/mcp/sse）优先于本动态段匹配。
        .route("/mcp/{provider}", post(mcp_provider_endpoint))
        .route("/mcp/ws", get(mcp_websocket))
        .route("/mcp/sse", get(mcp_sse))
        .route("/mcp/message/{session_id}", post(mcp_sse_message))
        .with_state(state)
}

/// 面板 SPA 首页（embed 的 index.html；前端未构建时为占位说明页）。
async fn spa_index() -> Html<String> {
    Html(embedded::spa_index())
}

/// 面板静态资源（Vite 产物 `/assets/*`）。
async fn spa_asset(Path(path): Path<String>) -> Response {
    // rust-embed key 是相对 dist 根的完整路径，路由捕获值需补 assets/ 前缀
    match embedded::asset(&format!("assets/{path}")) {
        Some(data) => (StatusCode::OK, [("content-type", mime_for(&path))], data).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("json") | Some("map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// 面板 favicon（public/favicon.svg 经 Vite 拷入 dist 根目录）。
async fn spa_favicon() -> Response {
    match embedded::asset("favicon.svg") {
        Some(data) => (StatusCode::OK, [("content-type", "image/svg+xml")], data).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn health(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    let snapshot = HealthSnapshot {
        status: "ok".to_string(),
        routing_mode: runtime.config.routing_mode_label(),
        proxy_mode: runtime.config.proxy.mode.to_string(),
        providers: runtime.service.provider_catalog(),
    };
    Json(snapshot)
}

async fn metrics(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    metrics_body(&runtime)
}

async fn providers(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    Json(runtime.service.provider_catalog())
}

async fn search(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(mut request): Json<UnifiedSearchRequest>,
) -> AppResult<Json<crate::models::UnifiedResponse>> {
    let claims = authorize(&headers, &state).await?;
    let runtime = state.runtime.read().await;
    if let Some(claims) = claims {
        request.client_id = Some(claims.client_id);
    }
    let response = runtime.service.search(request).await?;
    Ok(Json(response))
}

async fn provider_search(
    State(state): State<SharedState>,
    Path(provider_id): Path<String>,
    headers: HeaderMap,
    Json(mut request): Json<UnifiedSearchRequest>,
) -> AppResult<Json<crate::models::UnifiedResponse>> {
    let claims = authorize(&headers, &state).await?;
    let runtime = state.runtime.read().await;
    if let Some(claims) = claims {
        request.client_id = Some(claims.client_id);
    }
    request.options.provider_hints = vec![provider_id];
    let response = runtime.service.search(request).await?;
    Ok(Json(response))
}

async fn issue_wrapped_key(
    State(state): State<SharedState>,
    Json(input): Json<IssueWrappedKeyInput>,
) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let token = runtime.wrapped_keys.issue(
        &input.client_id,
        Duration::from_secs(input.ttl_seconds.unwrap_or(3600)),
    )?;
    Ok(Json(json!({"token": token})))
}

async fn revoke_wrapped_key(
    State(state): State<SharedState>,
    Json(input): Json<RevokeWrappedKeyInput>,
) -> AppResult<Json<Value>> {
    if let Some(token) = input.token {
        let runtime = state.runtime.read().await;
        let claims = runtime.wrapped_keys.validate(&token)?;
        drop(runtime);
        state
            .revocations
            .revoke_token_signature(&claims.signature)
            .await;
        return Ok(Json(json!({"revoked_signature": claims.signature})));
    }
    if let Some(client_id) = input.client_id {
        state.revocations.revoke_client(&client_id).await;
        return Ok(Json(json!({"revoked_client_id": client_id})));
    }
    Err(AppError::Validation(
        "token or client_id is required to revoke a wrapped key".to_string(),
    ))
}

async fn rotate_wrapped_key(
    State(state): State<SharedState>,
    Json(input): Json<RotateWrappedKeyInput>,
) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let claims = runtime.wrapped_keys.validate(&input.old_token)?;
    let token = runtime.wrapped_keys.issue(
        &input.client_id,
        Duration::from_secs(input.ttl_seconds.unwrap_or(3600)),
    )?;
    drop(runtime);
    state
        .revocations
        .revoke_token_signature(&claims.signature)
        .await;
    Ok(Json(json!({
        "token": token,
        "revoked_signature": claims.signature
    })))
}

async fn cache_prewarm(
    State(state): State<SharedState>,
    Json(input): Json<CachePrewarmInput>,
) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let outcomes = runtime.service.prewarm(input.requests).await;
    let report = outcomes
        .into_iter()
        .map(|outcome| match outcome {
            Ok(key) => json!({"status": "ok", "key": key}),
            Err(error) => json!({"status": "error", "error": error.to_string()}),
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({"results": report})))
}

async fn cache_invalidate(
    State(state): State<SharedState>,
    Json(input): Json<CacheInvalidateInput>,
) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let key = runtime.service.invalidate(&input.request).await?;
    Ok(Json(json!({"invalidated_key": key})))
}

async fn reload_config(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let mut runtime = state.runtime.write().await;
    *runtime = AppRuntime::from_config(AppConfig::load()?)?;
    Ok(Json(json!({"status": "reloaded"})))
}

// ---------------------------------------------------------------------------
// 管理面板只读汇总端点（GET /api/v1/admin/*，ADR-03 / SPEC §4.1）
// ---------------------------------------------------------------------------

async fn admin_overview(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let catalog = runtime.service.provider_catalog();
    let providers_total = catalog.len();
    let providers_available = catalog.iter().filter(|provider| provider.available).count();
    let stdio = runtime.stdio.list_status().await;
    let stdio_total = stdio.len();
    let stdio_online = stdio.iter().filter(|provider| provider.online).count();
    let sse_sessions = state.sse_hub.count().await;

    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "host": runtime.config.server.host,
        "port": runtime.config.server.port,
        "admin_port": runtime.config.server.admin_port,
        "routing_mode": runtime.config.routing_mode_label(),
        "proxy_mode": runtime.config.proxy.mode.to_string(),
        "redis_enabled": runtime.service.redis_enabled(),
        "memory_cache_enabled": true,
        "require_client_key": runtime.config.auth.require_client_key,
        "providers_total": providers_total,
        "providers_available": providers_available,
        "stdio_total": stdio_total,
        "stdio_online": stdio_online,
        "sse_sessions": sse_sessions,
    })))
}

async fn admin_stdio(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    Json(runtime.stdio.list_status().await)
}

async fn admin_stdio_tools(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    Json(runtime.stdio.list_tools_for(&id).await)
}

async fn admin_tools(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let catalog = runtime.service.provider_catalog();

    // 与 MCP tools/list 数据源一致：builtin = mcp::tool_definitions，stdio = registry.tool_definitions
    let mut tools = Vec::new();
    if let Some(array) = tool_definitions(&catalog).as_array() {
        for tool in array {
            let mut entry = tool.clone();
            entry["origin"] = json!("builtin");
            tools.push(entry);
        }
    }
    for tool in runtime.stdio.tool_definitions().await {
        let mut entry = tool;
        entry["origin"] = json!("stdio");
        tools.push(entry);
    }

    Ok(Json(json!({"tools": tools})))
}

async fn admin_config(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    Json(runtime.config.redacted_snapshot())
}

async fn admin_metrics(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    metrics_body(&runtime)
}

/// `/metrics` 与 `/api/v1/admin/metrics` 共用同一渲染逻辑（原样透传，不重复实现）。
fn metrics_body(runtime: &AppRuntime) -> (StatusCode, [(&'static str, &'static str); 1], String) {
    (
        StatusCode::OK,
        [("content-type", "text/plain; version=0.0.4; charset=utf-8")],
        runtime.service.metrics().render(),
    )
}

async fn admin_keys(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    let keys = runtime
        .wrapped_keys
        .alive_keys(&state.revocations)
        .await
        .into_iter()
        .map(|record| {
            json!({
                "client_id": record.client_id,
                "issued_at": epoch_to_rfc3339(record.issued_at_epoch),
                "expires_at": epoch_to_rfc3339(record.expires_at_epoch),
            })
        })
        .collect::<Vec<_>>();
    Json(json!({ "keys": keys }))
}

async fn admin_cache(State(state): State<SharedState>) -> impl IntoResponse {
    let runtime = state.runtime.read().await;
    Json(json!({
        "memory_cache_enabled": true,
        "redis_enabled": runtime.service.redis_enabled(),
        // 仅回显「是否配置了 Redis URL」布尔值，不回显 URL 原文（脱敏口径与 redacted_snapshot 一致）
        "redis_url_shadowed": runtime.config.cache.redis_url.is_some(),
    }))
}

fn epoch_to_rfc3339(epoch: u64) -> String {
    chrono::DateTime::from_timestamp(epoch as i64, 0)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

async fn mcp_endpoint(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    match authorize(&headers, &state).await {
        Ok(_claims) => {
            match handle_mcp_request(&state, request, language_hint(&headers), None).await {
                Ok(Some(response)) => (StatusCode::OK, Json(response)).into_response(),
                Ok(None) => StatusCode::NO_CONTENT.into_response(),
                Err(error) => (
                    error.status_code(),
                    Json(JsonRpcResponse::err(None, -32000, error.to_string())),
                )
                    .into_response(),
            }
        }
        Err(error) => (
            error.status_code(),
            Json(JsonRpcResponse::err(None, -32001, error.to_string())),
        )
            .into_response(),
    }
}

/// CHG-20261124 AC-9：`/mcp/{provider}` 作用域端点。
///
/// 与 `/mcp` 聚合端点的差别仅在 `tools/list`（只回该 provider 工具、去掉 `{id}__` 前缀）
/// 与 `tools/call`（可传原始工具名，服务端补前缀路由）。这样 mcporter 里每个旧条目
/// 只需把 `command/args` 换成 `url`，**server 名与工具名都保持不变**。
async fn mcp_provider_endpoint(
    State(state): State<SharedState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    Json(request): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    match authorize(&headers, &state).await {
        Ok(_claims) => match handle_mcp_request(
            &state,
            request,
            language_hint(&headers),
            Some(provider.as_str()),
        )
        .await
        {
            Ok(Some(response)) => (StatusCode::OK, Json(response)).into_response(),
            Ok(None) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => (
                error.status_code(),
                Json(JsonRpcResponse::err(None, -32000, error.to_string())),
            )
                .into_response(),
        },
        Err(error) => (
            error.status_code(),
            Json(JsonRpcResponse::err(None, -32001, error.to_string())),
        )
            .into_response(),
    }
}

async fn mcp_websocket(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    let _claims = authorize(&headers, &state).await?;
    Ok(ws
        .on_upgrade(move |socket| handle_websocket(socket, state))
        .into_response())
}

async fn mcp_sse(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Sse<impl futures::Stream<Item = Result<Event, Infallible>>>, AppError> {
    let _claims = authorize(&headers, &state).await?;
    let runtime = state.runtime.read().await;
    let keepalive = runtime.config.server.sse_keepalive_seconds;
    drop(runtime);

    let (session_id, receiver) = state.sse_hub.create_session().await;
    let endpoint_event = Event::default()
        .event("endpoint")
        .data(format!("/mcp/message/{session_id}"));
    let stream = stream::once(async { Ok::<Event, Infallible>(endpoint_event) }).chain(
        ReceiverStream::new(receiver).map(|response| {
            Ok(Event::default()
                .event("message")
                .data(serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_string())))
        }),
    );

    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(keepalive))
            .text("keepalive"),
    ))
}

async fn mcp_sse_message(
    State(state): State<SharedState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<JsonRpcRequest>,
) -> AppResult<StatusCode> {
    let _claims = authorize(&headers, &state).await?;
    if let Some(response) = handle_mcp_request(&state, request, language_hint(&headers), None).await? {
        state.sse_hub.send(&session_id, response).await?;
    }
    Ok(StatusCode::ACCEPTED)
}

async fn handle_websocket(mut socket: WebSocket, state: SharedState) {
    while let Some(message) = socket.recv().await {
        let Ok(message) = message else {
            break;
        };
        match message {
            Message::Text(text) => {
                let response = match serde_json::from_str::<JsonRpcRequest>(&text) {
                    Ok(request) => handle_mcp_request(&state, request, None, None)
                        .await
                        .map_err(|error| JsonRpcResponse::err(None, -32000, error.to_string())),
                    Err(error) => Ok(Some(JsonRpcResponse::err(None, -32700, error.to_string()))),
                };

                match response {
                    Ok(Some(response)) => {
                        if socket
                            .send(Message::Text(
                                serde_json::to_string(&response)
                                    .unwrap_or_else(|_| "{}".to_string())
                                    .into(),
                            ))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(response) => {
                        let _ = socket
                            .send(Message::Text(
                                serde_json::to_string(&response)
                                    .unwrap_or_else(|_| "{}".to_string())
                                    .into(),
                            ))
                            .await;
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

async fn handle_mcp_request(
    state: &SharedState,
    request: JsonRpcRequest,
    accept_language: Option<String>,
    scope: Option<&str>,
) -> AppResult<Option<JsonRpcResponse>> {
    let runtime = state.runtime.read().await;
    process_jsonrpc_request(
        &runtime,
        &state.revocations,
        request,
        accept_language.as_deref(),
        scope,
    )
    .await
}

async fn process_jsonrpc_request(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    request: JsonRpcRequest,
    accept_language: Option<&str>,
    scope: Option<&str>,
) -> AppResult<Option<JsonRpcResponse>> {
    let id = request.id.clone();

    let response = match request.method.as_str() {
        "initialize" => {
            let providers = runtime.service.provider_catalog();
            JsonRpcResponse::ok(
                id,
                json!({
                    "protocolVersion": request.params.get("protocolVersion").and_then(|value| value.as_str()).unwrap_or("2025-11-25"),
                    "capabilities": {
                        "tools": {"listChanged": true},
                        "streaming": {},
                        "resources": {"listChanged": false}
                    },
                    "serverInfo": {"name": match scope {
                        Some(scope) => format!("mcp-prism:{scope}"),
                        None => "mcp-prism".to_string(),
                    }, "version": env!("CARGO_PKG_VERSION")},
                    "instructions": initialize_instructions(&providers, &request.params, accept_language)
                }),
            )
        }
        "notifications/initialized" => return Ok(None),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => {
            // CHG-20261124 AC-9：作用域端点只暴露该 provider 的工具，且去掉 `{id}__` 前缀，
            // 使 openclaw 侧「server 名 + 原始工具名」的寻址方式零改动。
            let scoped_tools: Vec<Value> = match scope {
                Some(scope) => {
                    let prefix = format!("{scope}__");
                    let mut all = runtime.stdio.tool_definitions().await;
                    all.extend(runtime.service.remote_tool_definitions().await);
                    let mut tools: Vec<Value> = Vec::new();
                    for mut tool in all {
                        let name = match tool.get("name").and_then(|value| value.as_str()) {
                            Some(name) if name.starts_with(&prefix) => {
                                name[prefix.len()..].to_string()
                            }
                            _ => continue,
                        };
                        tool["name"] = json!(name);
                        tools.push(tool);
                    }
                    if tools.is_empty() {
                        return Err(AppError::Validation(format!(
                            "unknown MCP provider scope: {scope}"
                        )));
                    }
                    tools
                }
                None => {
                    let mut merged = tool_definitions(&runtime.service.provider_catalog());
                    if let Some(array) = merged.as_array_mut() {
                        array.extend(runtime.stdio.tool_definitions().await);
                        // CHG-20261124: 远程 MCP 原始工具一并暴露（name/description/inputSchema 保真）
                        array.extend(runtime.service.remote_tool_definitions().await);
                    }
                    merged.as_array().cloned().unwrap_or_default()
                }
            };
            JsonRpcResponse::ok(id, json!({"tools": scoped_tools}))
        }
        "resources/list" => JsonRpcResponse::ok(
            id,
            capability_summary_resource_list(&runtime.service.provider_catalog()),
        ),
        "resources/read" => {
            let uri = request
                .params
                .get("uri")
                .and_then(|value| value.as_str())
                .ok_or_else(|| AppError::Validation("resource uri is required".to_string()))?;
            let result = capability_summary_resource_read(uri, &runtime.service.provider_catalog())
                .ok_or_else(|| AppError::Validation(format!("unknown resource: {uri}")))?;
            JsonRpcResponse::ok(id, result)
        }
        "tools/call" => {
            let raw_name = request
                .params
                .get("name")
                .and_then(|value| value.as_str())
                .ok_or_else(|| AppError::Validation("tool name is required".to_string()))?;
            // 作用域端点允许模型传原始工具名，这里补回命名空间前缀再路由。
            let name = match scope {
                Some(scope) if !raw_name.contains("__") => format!("{scope}__{raw_name}"),
                _ => raw_name.to_string(),
            };
            let arguments = request
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let tool_result = process_tool_call(runtime, revocations, &name, arguments).await?;
            JsonRpcResponse::ok(
                id,
                json!({
                    "content": [{"type": "text", "text": serde_json::to_string_pretty(&tool_result)?}],
                    "structuredContent": tool_result,
                    "isError": false
                }),
            )
        }
        method => JsonRpcResponse::err(id, -32601, format!("unknown method: {method}")),
    };

    Ok(Some(response))
}

async fn process_tool_call(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    name: &str,
    arguments: Value,
) -> AppResult<Value> {
    match name {
        "unified_search" => {
            let search_request = serde_json::from_value::<UnifiedSearchRequest>(arguments)?;
            Ok(serde_json::to_value(
                runtime.service.search(search_request).await?,
            )?)
        }
        "provider_catalog" => {
            // MCP structuredContent 必须是对象（规范要求），裸数组会被 mcporter 等严格客户端判为格式错误
            let catalog = runtime.service.provider_catalog();
            Ok(json!({
                "providers": catalog,
                "total": catalog.len()
            }))
        }
        "issue_wrapped_key" => {
            let payload = serde_json::from_value::<IssueWrappedKeyInput>(arguments)?;
            let token = runtime.wrapped_keys.issue(
                &payload.client_id,
                Duration::from_secs(payload.ttl_seconds.unwrap_or(3600)),
            )?;
            Ok(json!({"token": token}))
        }
        "revoke_wrapped_key" => {
            let payload = serde_json::from_value::<RevokeWrappedKeyInput>(arguments)?;
            if let Some(token) = payload.token {
                let claims = runtime.wrapped_keys.validate(&token)?;
                revocations.revoke_token_signature(&claims.signature).await;
                Ok(json!({"revoked_signature": claims.signature}))
            } else if let Some(client_id) = payload.client_id {
                revocations.revoke_client(&client_id).await;
                Ok(json!({"revoked_client_id": client_id}))
            } else {
                Err(AppError::Validation(
                    "token or client_id is required".to_string(),
                ))
            }
        }
        "cache_prewarm" => {
            let payload = serde_json::from_value::<CachePrewarmInput>(arguments)?;
            let results = runtime.service.prewarm(payload.requests).await;
            Ok(json!({
                "results": results.into_iter().map(|item| match item {
                    Ok(key) => json!({"status": "ok", "key": key}),
                    Err(error) => json!({"status": "error", "error": error.to_string()}),
                }).collect::<Vec<_>>()
            }))
        }
        "cache_invalidate" => {
            let payload = serde_json::from_value::<CacheInvalidateInput>(arguments)?;
            let key = runtime.service.invalidate(&payload.request).await?;
            Ok(json!({"invalidated_key": key}))
        }
        "remote_mcp_call" => {
            #[derive(serde::Deserialize)]
            struct RemoteMcpCallInput {
                server: String,
                tool: String,
                #[serde(default)]
                arguments: Value,
            }
            let payload = serde_json::from_value::<RemoteMcpCallInput>(arguments)?;
            Ok(runtime
                .service
                .remote_mcp_call(&payload.server, &payload.tool, payload.arguments)
                .await?)
        }
        _ if name.starts_with("search_") => {
            let provider_id = name.trim_start_matches("search_").to_string();
            let mut search_request = serde_json::from_value::<UnifiedSearchRequest>(arguments)?;
            search_request.options.provider_hints = vec![provider_id];
            Ok(serde_json::to_value(
                runtime.service.search(search_request).await?,
            )?)
        }
        _ if runtime.stdio.has_tool(name).await => {
            // stdio 型 MCP 工具透传：{provider_id}__{tool_name} → 子进程
            runtime.stdio.call_tool(name, arguments).await
        }
        _ if runtime.service.has_remote_tool(name).await => {
            // 远程 MCP 工具透传：{server_id}__{tool_name} → 端点 tools/call
            runtime.service.call_remote_tool(name, arguments).await
        }
        _ => Err(AppError::Validation(format!("unknown tool: {name}"))),
    }
}

fn language_hint(headers: &HeaderMap) -> Option<String> {
    headers
        .get("accept-language")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
}

async fn authorize(
    headers: &HeaderMap,
    state: &SharedState,
) -> AppResult<Option<WrappedApiKeyClaims>> {
    let runtime = state.runtime.read().await;
    if !runtime.config.auth.require_client_key {
        return Ok(None);
    }

    let header = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::Auth("missing Authorization header".to_string()))?;

    let token = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
        .ok_or_else(|| AppError::Auth("expected Bearer token".to_string()))?;

    let claims = runtime.wrapped_keys.validate(token)?;
    drop(runtime);
    if state.revocations.is_revoked(&claims).await {
        return Err(AppError::Auth("wrapped key has been revoked".to_string()));
    }
    Ok(Some(claims))
}

#[derive(Debug, Deserialize)]
struct IssueWrappedKeyInput {
    client_id: String,
    #[serde(default)]
    ttl_seconds: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RevokeWrappedKeyInput {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RotateWrappedKeyInput {
    client_id: String,
    old_token: String,
    #[serde(default)]
    ttl_seconds: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CachePrewarmInput {
    requests: Vec<UnifiedSearchRequest>,
}

#[derive(Debug, Deserialize)]
struct CacheInvalidateInput {
    request: UnifiedSearchRequest,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn test_router() -> Router {
        let mut config = AppConfig::load().unwrap();
        config.auth.require_client_key = false;
        let state: SharedState = Arc::new(AppState {
            runtime: Arc::new(RwLock::new(AppRuntime::from_config(config).unwrap())),
            revocations: Arc::new(RevocationRegistry::new()),
            sse_hub: Arc::new(SseSessionHub::default()),
        });
        build_router(state)
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn root_serves_spa_html() {
        // / 迁移为 SPA（原 JSON 快照改挂 /api/v1/admin/config）
        let app = test_router().await;
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(content_type.starts_with("text/html"));
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8_lossy(&body).to_string();
        assert!(html.contains("<!doctype") || html.contains("<html"));
        assert!(!html.trim_start().starts_with('{'));
    }

    #[tokio::test]
    async fn admin_config_returns_redacted_snapshot() {
        // 原 GET / 的 JSON 快照语义迁移到 /api/v1/admin/config（SPEC §4.3）
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["host"].is_string());
        assert!(json["port"].is_number());
        assert!(json["routing_mode"].is_string());
        assert!(json["providers"].is_array());
    }

    #[tokio::test]
    async fn admin_overview_returns_aggregate_shape() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/overview")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["version"].is_string());
        assert!(json["providers_total"].as_u64().unwrap() >= 1);
        let providers_total = json["providers_total"].as_u64().unwrap();
        let providers_available = json["providers_available"].as_u64().unwrap();
        assert!(providers_available <= providers_total);
        assert_eq!(json["stdio_total"], json!(0));
        assert_eq!(json["stdio_online"], json!(0));
        assert_eq!(json["sse_sessions"], json!(0));
        assert_eq!(json["memory_cache_enabled"], json!(true));
    }

    #[tokio::test]
    async fn admin_stdio_and_tools_endpoints() {
        let app = test_router().await;

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/stdio")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let stdio: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(stdio.as_array().unwrap().is_empty());

        // 未知 provider 的工具清单：空数组而非 404（面板可安全渲染）
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/stdio/nope/tools")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let tools: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(tools.as_array().unwrap().is_empty());

        // 工具全览：builtin 来源标注 + 与 MCP tools/list 数量一致（DoD #4）
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/tools")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let admin_tools = json["tools"].as_array().unwrap().clone();
        assert!(!admin_tools.is_empty());
        assert!(
            admin_tools
                .iter()
                .all(|tool| tool["origin"] == "builtin" || tool["origin"] == "stdio")
        );

        let mcp_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = mcp_response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let mcp_tools = json["result"]["tools"].as_array().unwrap();
        assert_eq!(admin_tools.len(), mcp_tools.len());
        assert_eq!(
            admin_tools
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            mcp_tools
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn admin_keys_lifecycle() {
        let app = test_router().await;

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/wrapped-keys")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"client_id":"panel-client","ttl_seconds":600}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let issued: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let token = issued["token"].as_str().unwrap().to_string();

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/keys")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let keys = json["keys"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["client_id"], "panel-client");
        assert!(keys[0]["issued_at"].as_str().unwrap().contains('T'));
        // 响应体不含 token 明文
        assert!(!serde_json::to_string(&json).unwrap().contains(&token));

        // 撤销后概览剔除
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/wrapped-keys/revoke")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::json!({"token": token}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/keys")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["keys"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn admin_cache_and_metrics_endpoints() {
        let app = test_router().await;

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/cache")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["memory_cache_enabled"], json!(true));
        assert_eq!(json["redis_enabled"], json!(false));
        assert_eq!(json["redis_url_shadowed"], json!(false));

        // admin/metrics 与 /metrics 同一渲染口径
        let admin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin.status(), StatusCode::OK);
        let admin_body = admin.into_body().collect().await.unwrap().to_bytes();
        let plain = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let plain_body = plain.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(admin_body, plain_body);
        assert!(String::from_utf8_lossy(&admin_body).contains("mcp_prism_search_requests_total"));
    }

    #[tokio::test]
    async fn spa_asset_missing_returns_404() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/assets/nonexistent-xyz.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn metrics_endpoint_is_available() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn mcp_tools_list_is_available() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["result"]["tools"].as_array().unwrap().len() >= 6);
    }

    #[tokio::test]
    async fn initialize_returns_short_instructions() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let instructions = json["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("unified_search"));
        assert!(instructions.len() < 160);
    }

    #[tokio::test]
    async fn initialize_supports_zh_and_domain_focus() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("accept-language", "zh-CN")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","_meta":{"mcpPrism":{"preferredDomain":"coding"}},"clientInfo":{"name":"Cursor","version":"1.0"}}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let instructions = json["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("重点能力"));
        assert!(instructions.contains(crate::mcp::CAPABILITY_SUMMARY_ZH_URI));
        assert!(instructions.len() < 140);
    }

    #[tokio::test]
    async fn capability_summary_resource_is_readable() {
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":"mcp-prism://capability-summary"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let text = json["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("MCP Prism Capability Summary"));
    }
}
