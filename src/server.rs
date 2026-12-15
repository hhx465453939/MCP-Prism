use std::{
    collections::{HashMap, HashSet, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        Path, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{
        Html, IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{delete, get, post},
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
    tokens::{ExposureMode, McpAccess, TokenIdentity, TokenKind, TokenProfile, TokenProfilePatch, TokenStore},
};

/// 最近调用环形缓冲的容量（里程碑 M4）。
const RECENT_CALLS_CAPACITY: usize = 200;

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

/// 最近一次 MCP 调用的记录（不持久化，仅内存环形缓冲）。
#[derive(Debug, Clone, serde::Serialize)]
struct CallRecord {
    at: String,
    token_label: String,
    method: String,
    target: String,
    duration_ms: u64,
    ok: bool,
    error: Option<String>,
}

#[derive(Clone)]
struct AppState {
    runtime: SharedRuntime,
    revocations: Arc<RevocationRegistry>,
    sse_hub: Arc<SseSessionHub>,
    /// 静态令牌库（CHG-20261204）
    tokens: Arc<TokenStore>,
    /// 最近调用（环形缓冲）
    recent_calls: Arc<Mutex<VecDeque<CallRecord>>>,
    /// 网关暴露面配置（来源过滤热生效）
    network: Arc<RwLock<crate::network::NetworkConfig>>,
    /// 待确认的网络变更（30 秒防自锁窗口）
    pending_network: Arc<Mutex<Option<PendingNetworkChange>>>,
    /// 监听任务句柄（热切换时 abort 旧的）
    listeners: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    /// 每令牌限流（`TokenProfile.rate_limit_rpm`；仅统计 tools/call）
    token_rate: Arc<TokenRateLimiter>,
    /// GitHub Release 自更新管理器（CHG-20261215-M4）
    update: crate::update::UpdateManager,
}

/// 令牌级滑动窗口限流（60 秒窗口，内存态）。
#[derive(Default)]
struct TokenRateLimiter {
    hits: Mutex<HashMap<String, VecDeque<std::time::Instant>>>,
}

impl TokenRateLimiter {
    fn check(&self, token_id: &str, rpm: u32) -> AppResult<()> {
        if rpm == 0 {
            return Ok(());
        }
        let now = std::time::Instant::now();
        let window = Duration::from_secs(60);
        let mut guard = self
            .hits
            .lock()
            .map_err(|_| AppError::Internal("token rate limiter lock poisoned".to_string()))?;
        let hits = guard.entry(token_id.to_string()).or_default();
        while let Some(front) = hits.front() {
            if now.duration_since(*front) >= window {
                hits.pop_front();
            } else {
                break;
            }
        }
        if hits.len() >= rpm as usize {
            return Err(AppError::Auth(format!(
                "token rate limit exceeded ({rpm} requests/min)"
            )));
        }
        hits.push_back(now);
        Ok(())
    }
}

/// 一次「已应用但未确认」的网络变更。
struct PendingNetworkChange {
    /// 回滚目标（变更前的配置）
    rollback: crate::network::NetworkConfig,
    /// 确认截止时刻（epoch 秒）
    deadline: u64,
}

impl AppState {
    fn record_call(&self, record: CallRecord) {
        let Ok(mut guard) = self.recent_calls.lock() else {
            return;
        };
        if guard.len() >= RECENT_CALLS_CAPACITY {
            guard.pop_front();
        }
        guard.push_back(record);
    }

    fn recent_calls(&self, limit: usize) -> Vec<CallRecord> {
        let Ok(guard) = self.recent_calls.lock() else {
            return Vec::new();
        };
        let take = limit.min(guard.len());
        guard.iter().rev().take(take).rev().cloned().collect()
    }
}

type SharedState = Arc<AppState>;

pub async fn serve(config: AppConfig) -> AppResult<()> {
    // CHG-20261204 M11：监听地址来自 `config/prism/network.json`（不存在则按 .env 初始化）。
    // 先算出要绑的地址集合，但**不在这里 bind**——要等 router 造好才能 spawn，
    // 而 router 依赖 state，state 又需要 network 配置。顺序见下方。
    let network_config = crate::network::NetworkConfig::load_or_init(&config.server.host);
    let bind_addresses = network_config.effective_bind(&config.server.host);
    let admin_bind_addresses = network_config.effective_admin_bind(&config.server.host);

    // CHG-20261126: 端口先 bind、再初始化 provider。
    // 初始化约 60~90s（16 个 stdio 串行握手 + 21 个远程 tools/list）；若端口未监听，
    // 客户端（pi / openclaw）启动瞬间即拿到 ECONNREFUSED，表现为 `mcp-prism: failed: fetch failed`。
    // 因此下面会在起 provider 之前先把端口占上（内核 backlog 排队，初始化完成后继续服务）。
    let app_runtime = AppRuntime::from_config(config.clone())?;
    // 先留两份句柄：provider 初始化要在端口 bind 之后做，而 app_runtime 随后会被 move 进 state。
    let stdio_handle = app_runtime.stdio.clone();
    let service_handle = app_runtime.service.clone();
    let runtime: SharedRuntime = Arc::new(RwLock::new(app_runtime));

    // CHG-20261204: 静态令牌库。首次启动 bootstrap 一枚 admin 令牌并在日志中一次性提示。
    let token_store = TokenStore::load(&config.auth.tokens_file)?;
    if let Some(bootstrap) = token_store.bootstrap_admin("bootstrap-admin")? {
        tracing::warn!(
            path = %token_store.path().display(),
            "no tokens found; generated one admin token (shown once): {bootstrap}"
        );
    }

    let update_manager = crate::update::UpdateManager::from_env();
    let state = Arc::new(AppState {
        runtime,
        revocations: Arc::new(RevocationRegistry::new()),
        sse_hub: Arc::new(SseSessionHub::default()),
        tokens: Arc::new(token_store),
        recent_calls: Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_CALLS_CAPACITY))),
        network: Arc::new(RwLock::new(crate::network::NetworkConfig::load_or_init(
            &config.server.host,
        ))),
        pending_network: Arc::new(Mutex::new(None)),
        listeners: Arc::new(Mutex::new(Vec::new())),
        token_rate: Arc::new(TokenRateLimiter::default()),
        update: update_manager,
    });
    // 先把监听全部 bind 起来（此时 state 已就绪、router 可造），再回去初始化 provider。
    // 这样端口在启动第一秒就 LISTEN，且 network.json 的多地址配置一次生效。
    let app = build_router(state.clone());
    let mut handles: Vec<tokio::task::JoinHandle<()>> =
        bind_listeners(&bind_addresses, config.server.port, &app).await?;
    if config.server.admin_port > 0 {
        let admin_handles =
            bind_listeners(&admin_bind_addresses, config.server.admin_port, &app).await?;
        handles.extend(admin_handles);
    }
    {
        let mut slot = state
            .listeners
            .lock()
            .map_err(|_| AppError::Internal("listener lock poisoned".to_string()))?;
        slot.extend(handles);
    }

    // provider 初始化（stdio 握手 + 远程 tools/list 索引）
    stdio_handle.init(&config).await;
    service_handle.init_remote_tools().await;

    tracing::info!(
        mcp = ?bind_addresses,
        admin = ?admin_bind_addresses,
        port = config.server.port,
        admin_port = config.server.admin_port,
        "mcp-prism listening"
    );

    // 被动更新检查（默认 6h 一次；只缓存提示，不静默重启，除非 MCP_PRISM_AUTO_UPDATE=true）。
    let _update_checker =
        crate::update::spawn_passive_checker_from_env(state.update.clone());

    // 监听都在独立任务里跑；主任务只负责不退出。
    std::future::pending::<()>().await;
    Ok(())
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

        let access = McpAccess::default();
        if let Some(response) =
            process_jsonrpc_request(&runtime, &revocations, request, None, None, &access).await?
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

/// 测试/嵌入式入口：用现成的 runtime + 令牌库 + 网络配置构造完整路由。
///
/// 供集成测试（`tests/smart_gateway_test.rs` 等）和本地演示复用，不改变生产启动路径。
pub fn build_router_from_parts(
    runtime: AppRuntime,
    tokens: TokenStore,
    network: crate::network::NetworkConfig,
) -> Router {
    let state: SharedState = Arc::new(AppState {
        runtime: Arc::new(RwLock::new(runtime)),
        revocations: Arc::new(RevocationRegistry::new()),
        sse_hub: Arc::new(SseSessionHub::default()),
        tokens: Arc::new(tokens),
        recent_calls: Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_CALLS_CAPACITY))),
        network: Arc::new(RwLock::new(network)),
        pending_network: Arc::new(Mutex::new(None)),
        listeners: Arc::new(Mutex::new(Vec::new())),
        token_rate: Arc::new(TokenRateLimiter::default()),
        update: crate::update::UpdateManager::new(crate::update::UpdateOptions {
            disabled: true,
            ..crate::update::UpdateOptions::from_env()
        }),
    });
    build_router(state)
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
        // CHG-20261204 令牌网关：Web 端发/换/撤销 key + 最近调用
        .route(
            "/api/v1/admin/tokens",
            get(admin_tokens_list).post(admin_tokens_create),
        )
        .route("/api/v1/admin/tokens/{id}/rotate", post(admin_tokens_rotate))
        .route(
            "/api/v1/admin/tokens/{id}",
            delete(admin_tokens_revoke).patch(admin_tokens_update),
        )
        .route(
            "/api/v1/admin/connect-snippets",
            get(admin_connect_snippets),
        )
        .route("/api/v1/admin/calls", get(admin_calls))
        .route(
            "/api/v1/admin/network/interfaces",
            get(admin_network_interfaces),
        )
        .route(
            "/api/v1/admin/network",
            get(admin_network_get).put(admin_network_put),
        )
        .route("/api/v1/admin/network/confirm", post(admin_network_confirm))
        // M12：MCP 全生命周期管理
        .route("/api/v1/admin/mcp-servers", get(mcp_servers_list).post(mcp_servers_create))
        .route(
            "/api/v1/admin/mcp-servers/{id}",
            axum::routing::put(mcp_servers_update).delete(mcp_servers_delete),
        )
        .route("/api/v1/admin/mcp-servers/{id}/restart", post(mcp_servers_restart))
        .route("/api/v1/admin/mcp-servers/{id}/test", post(mcp_servers_test))
        .route("/api/v1/admin/mcp-servers/{id}/logs", get(mcp_servers_logs))
        // M13：舰队配置联动
        .route("/api/v1/admin/fleet", get(fleet_list))
        .route("/api/v1/admin/fleet/preview", post(fleet_preview))
        .route("/api/v1/admin/fleet/sync", post(fleet_sync))
        .route("/api/v1/admin/session", get(admin_session))
        .route("/api/v1/admin/doctor", get(admin_doctor))
        .route("/api/v1/admin/stack", get(admin_stack))
        .route("/api/v1/admin/servers", get(admin_servers))
        .route("/api/v1/admin/env-status", get(admin_env_status))
        .route("/api/v1/admin/tools/try", post(admin_tools_try))
        .route("/api/v1/admin/update/status", get(admin_update_status))
        .route("/api/v1/admin/update/check", post(admin_update_check))
        .route("/api/v1/admin/update/apply", post(admin_update_apply))
        .route("/api/v1/admin/update/rollback", post(admin_update_rollback))
        // 统一鉴权层：SPA 静态资源与 /health 公开；admin 路由强制 admin 级令牌；
        // 其余（/mcp*、/api/v1/*、/metrics）在 require_client_key=true 时要求任意有效令牌。
        .fallback(spa_fallback)
        .layer(middleware::from_fn_with_state(state.clone(), auth_gate))
        .layer(middleware::from_fn_with_state(state.clone(), ip_gate))
        .with_state(state)
}

/// 从 header 或 URL query 中取令牌（CHG-20261204 ADR-03）。
///
/// 顺序：先 `Authorization: Bearer`，缺失再取 `?token=`。
/// 这样标准 MCP 客户端用 header，运维粘贴 URL 用 query，两者等价。
fn presented_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok())
        && let Some(token) = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
    {
        let token = token.trim();
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }
    let query = query?;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key == "token" && !value.is_empty() {
            return Some(percent_decode(value));
        }
    }
    None
}

/// 最小 percent-decoding（只处理 `%XX`，令牌不含其他特殊字符）。
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &input[index + 1..index + 3];
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 该路径是否恒定公开（恒定免鉴权）。
///
/// 依据 SPEC §4.2：`/health` 供容器/监控探活；`/`、`/assets/*`、`/favicon.svg`
/// 是登录门渲染所必需的静态资源，若被挡住面板永远显示不出来。
fn is_public_path(path: &str) -> bool {
    if matches!(
        path,
        "/" | "/health" | "/favicon.svg" | "/favicon.ico" | "/servers" | "/keys" | "/activity" | "/settings"
    ) || path.starts_with("/assets/")
        || path.starts_with("/_next/")
    {
        return true;
    }
    // 根级静态文件（图标/字体/图片/robots 等），不在 /api 与 /mcp 命名空间内。
    if !path.starts_with("/api/")
        && !path.starts_with("/mcp")
        && let Some((_, ext)) = path.rsplit('/').next().unwrap_or("").rsplit_once('.')
    {
        return matches!(
            ext.to_ascii_lowercase().as_str(),
            "svg" | "ico" | "png" | "jpg" | "jpeg" | "webp" | "css" | "js" | "mjs" | "woff" | "woff2" | "txt" | "map" | "webmanifest"
        );
    }
    false
}

/// 该路径是否属于「admin 级」路由。
fn is_admin_path(path: &str) -> bool {
    path.starts_with("/api/v1/admin/") && path != "/api/v1/admin/session"
}

/// 登录态探针：必须匿名可调（SPEC §4.2）。
///
/// 面板要在**拿到令牌之前**就知道该不该显示登录门，所以这个端点不能因为
/// `require_client_key=true` 就 401，否则前端只能靠 catch 兜错、控制台留噪音。
fn is_anonymous_probe(path: &str) -> bool {
    path == "/api/v1/admin/session"
}

// 统一鉴权中间件的规则（CHG-20261204 M2）：
// - 公开路径直接放行；
// - `/api/v1/admin/*`（除 `/session`）恒定要求 admin 级令牌；
// - 其余路径在 `require_client_key=true` 时要求任意有效令牌，否则放行；
// - 校验通过时把令牌身份放进请求扩展，供 handler 记录调用标签。
/// 来源 IP 白名单中间件（CHG-20261204 M11）。
///
/// 读的是 `Arc<RwLock<NetworkConfig>>`，所以白名单变更**毫秒级热生效**，不重绑端口。
/// 回环地址在 `allow_localhost_always=true` 时硬放行——避免远程操作把自己和三虾一鸭
/// 一起锁在外面。
async fn ip_gate(
    State(state): State<SharedState>,
    request: Request,
    next: Next,
) -> Response {
    let remote = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0.ip());

    if let Some(ip) = remote {
        let verdict = {
            let config = state.network.read().await;
            config.check_source(ip)
        };
        if let Err(reason) = verdict {
            // 结构化审计日志：只记来源与原因，绝不记 token
            tracing::warn!(source = %ip, path = %request.uri().path(), "rejected by ip allowlist: {reason}");
            return (StatusCode::FORBIDDEN, "source address not allowed").into_response();
        }
    }
    next.run(request).await
}

async fn auth_gate(
    State(state): State<SharedState>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_string();
    if is_public_path(&path) {
        return next.run(request).await;
    }

    let query = request.uri().query().map(|value| value.to_string());
    let presented = presented_token(request.headers(), query.as_deref());

    let identity = match presented.as_deref() {
        Some(token) => match state.tokens.verify(token) {
            Ok(identity) => identity,
            Err(error) => return error.into_response(),
        },
        None => None,
    };

    if is_admin_path(&path) {
        return match identity {
            Some(identity) if identity.kind == TokenKind::Admin => {
                request.extensions_mut().insert(identity);
                next.run(request).await
            }
            Some(_) => AppError::Auth(
                "admin token required for this endpoint (client token is not enough)".to_string(),
            )
            .into_response(),
            None => AppError::Auth(
                "missing token: send `Authorization: Bearer <token>` or append `?token=<token>`"
                    .to_string(),
            )
            .into_response(),
        };
    }

    // 登录态探针：匿名放行（有有效令牌时仍注入扩展，供 handler 回显身份）。
    if is_anonymous_probe(&path) {
        if let Some(identity) = identity {
            request.extensions_mut().insert(identity);
        }
        return next.run(request).await;
    }

    // 非 admin 路由：是否强制取决于 require_client_key。
    let require = {
        let runtime = state.runtime.read().await;
        runtime.config.auth.require_client_key
    };
    if require && identity.is_none() {
        return AppError::Auth(
            "missing or invalid token: send `Authorization: Bearer <token>` or append `?token=<token>`"
                .to_string(),
        )
        .into_response();
    }

    if let Some(identity) = identity {
        // URL 携带令牌时补一个等价 header：下游 `authorize()` 只认 header，
        // 由中间件统一把 `?token=` 归一化，避免每个 handler 各写一遍解析。
        if !request.headers().contains_key("authorization")
            && let Some(token) = presented.as_deref()
            && let Ok(value) = format!("Bearer {token}").parse()
        {
            request.headers_mut().insert("authorization", value);
        }
        request.extensions_mut().insert(identity);
    }
    next.run(request).await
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

/// Next.js 静态导出 + 清洁路由统一入口（`/_next/static/*`、`/servers` 等）。
async fn spa_fallback(uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    if raw_path.is_empty() {
        return (StatusCode::OK, [("content-type", "text/html; charset=utf-8")], embedded::spa_index())
            .into_response();
    }
    // 1) 精确静态资源（含 `/_next/static/*`、`/favicon.svg`、`/assets/*`）。
    if let Some(data) = embedded::asset(raw_path) {
        let immutable = raw_path.starts_with("_next/static/");
        let cache = if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "public, max-age=300"
        };
        return (
            StatusCode::OK,
            [
                ("content-type", mime_for(raw_path)),
                ("cache-control", cache),
            ],
            data,
        )
            .into_response();
    }
    // 2) 清洁路由 HTML 文件（servers → servers.html 或 servers/index.html）。
    if let Some(html) = embedded::resolve_route_html(raw_path) {
        return (
            StatusCode::OK,
            [
                ("content-type", "text/html; charset=utf-8"),
                ("cache-control", "no-cache"),
            ],
            html,
        )
            .into_response();
    }
    // 3) 缺失的静态资源/API 不能回退到 index.html（否则会返回 200 掩盖坏链）。
    if raw_path.starts_with("_next/")
        || raw_path.starts_with("assets/")
        || raw_path.starts_with("api/")
        || raw_path.starts_with("mcp")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    // 4) SPA fallback：未知前端路由一律回 index.html（由客户端路由/登录门处理）。
    (
        StatusCode::OK,
        [
            ("content-type", "text/html; charset=utf-8"),
            ("cache-control", "no-cache"),
        ],
        embedded::spa_index(),
    )
        .into_response()
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("json") | Some("map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("txt") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("wasm") => "application/wasm",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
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
    // CHG-20261204 M9：修掉「点一次重载配置就把 16 个 stdio provider 全清零」的线上暗雷。
    //
    // 旧实现 `*runtime = AppRuntime::from_config(...)` 会造出一个
    // `StdioMcpRegistry::empty()`：既不调 `init()`，也不回收旧子进程。
    // 现在改为：复用同一个 registry 做**增量 diff**，只动新增/变更/移除的 provider。
    let new_config = AppConfig::load()?;

    // 先把 stdio 句柄取出来（Arc 克隆，很便宜），后面所有重活都在锁外做，
    // 避免 22 个远程 MCP 的 tools/list 探测把写锁占住 60~90 秒、卡死全部请求。
    let stdio = {
        let runtime = state.runtime.read().await;
        runtime.stdio.clone()
    };

    let stdio_report = stdio.sync_from_config(&new_config).await;

    // 适配器/路由/缓存/限流随新配置重建，但复用同一个 stdio registry（工具面不丢）。
    let service = SearchService::new(&new_config, &stdio)?;
    service.init_remote_tools().await;

    {
        let mut runtime = state.runtime.write().await;
        runtime.service = service;
        runtime.config = new_config;
        // 注：`wrapped_keys` / `secret_cipher` 有意保持不动——
        // 换 HMAC/加密密钥仍以重启为准，避免重载把已签发 wrapped key 的账本抹掉。
    }

    Ok(Json(json!({
        "status": "reloaded",
        "stdio": stdio_report,
    })))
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

/// GET /api/v1/admin/doctor —— 实时体检报告（与 `mcp-prism doctor --json` 同口径）。
async fn admin_doctor(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let inputs = {
        let runtime = state.runtime.read().await;
        let network = state.network.read().await.clone();
        let catalog = runtime.service.provider_catalog();
        let stdio = runtime.stdio.list_status().await;
        let stdio_online = stdio.iter().filter(|item| item.online).count();
        crate::cli_doctor::DoctorInputs {
            version: env!("CARGO_PKG_VERSION").to_string(),
            host: runtime.config.server.host.clone(),
            mcp_port: runtime.config.server.port,
            admin_port: runtime.config.server.admin_port,
            bind_addresses: network.effective_bind(&runtime.config.server.host),
            admin_bind_addresses: network.effective_admin_bind(&runtime.config.server.host),
            providers_total: catalog.len(),
            providers_available: catalog.iter().filter(|provider| provider.available).count(),
            stdio_total: stdio.len(),
            stdio_online: Some(stdio_online),
        }
    };
    let report = crate::cli_doctor::build_report(inputs).await;
    Ok(Json(serde_json::to_value(report)?))
}

/// GET /api/v1/admin/stack —— 当前 stdio 栈画像（只读；导出/打包走 `mcp-prism stack` CLI）。
async fn admin_stack(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let entries = crate::stack::inspect(&runtime.config.stdio_providers);
    Ok(Json(json!({
        "entries": entries,
        "command_hints": {
            "inspect": "mcp-prism stack inspect --json",
            "export_docker": "mcp-prism stack export-docker --out <dir>",
            "backup": "mcp-prism stack backup --out <dir>"
        }
    })))
}

/// GET /api/v1/admin/servers —— 统一视图（stdio + remote + builtin + 聚合内置工具）。
async fn admin_servers(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let runtime = state.runtime.read().await;
    let stdio_configs = runtime.config.stdio_providers.clone();
    let stdio_status = runtime.stdio.list_status().await;
    let status_map: HashMap<String, (bool, usize)> = stdio_status
        .iter()
        .map(|item| (item.id.clone(), (item.online, item.tool_count)))
        .collect();
    let remote_configs = runtime.config.providers.remote_mcp.clone();
    let all_tools = collect_all_tool_definitions(&runtime).await;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for tool in &all_tools {
        if let Some(name) = tool.get("name").and_then(Value::as_str) {
            *counts
                .entry(crate::smart_gateway::tool_provider(name))
                .or_insert(0) += 1;
        }
    }
    let mut present: HashSet<String> = HashSet::new();
    let mut servers: Vec<Value> = Vec::new();
    for config in &stdio_configs {
        let (online, tool_count) = status_map
            .get(&config.id)
            .copied()
            .unwrap_or((false, 0));
        present.insert(config.id.clone());
        let mut view = stdio_view(config, online, tool_count);
        view["kind"] = json!("stdio");
        view["latency_ms"] = json!(0);
        view["transport"] = json!("stdio");
        view["error_summary"] = if online {
            Value::Null
        } else {
            json!("stdio subprocess offline")
        };
        servers.push(view);
    }
    for config in &remote_configs {
        let tool_count = counts.get(&config.id).copied().unwrap_or(0);
        present.insert(config.id.clone());
        let mut view = remote_view(config);
        view["kind"] = json!("remote");
        view["enabled"] = json!(true);
        view["online"] = json!(tool_count > 0);
        view["tool_count"] = json!(tool_count);
        view["latency_ms"] = json!(0);
        view["transport"] = json!("remote");
        view["error_summary"] = if tool_count > 0 {
            Value::Null
        } else {
            json!("no tools indexed (upstream tools/list failed or empty)")
        };
        servers.push(view);
    }
    let catalog = runtime.service.provider_catalog();
    for entry in &catalog {
        if !present.insert(entry.id.clone()) {
            continue;
        }
        let tool_count = counts.get(&entry.id).copied().unwrap_or(0);
        servers.push(json!({
            "id": entry.id,
            "kind": "builtin",
            "title": entry.title,
            "category": entry.category,
            "enabled": entry.available,
            "online": entry.available,
            "tool_count": tool_count,
            "latency_ms": 0,
            "transport": "builtin",
            "error_summary": if entry.available {
                Value::Null
            } else {
                json!("provider not configured / unavailable")
            },
        }));
    }
    let builtin_count = counts.get("builtin").copied().unwrap_or(0);
    servers.push(json!({
        "id": "builtin",
        "kind": "builtin",
        "title": "Prism Built-in",
        "category": "builtin",
        "enabled": true,
        "online": true,
        "tool_count": builtin_count,
        "latency_ms": 0,
        "transport": "builtin",
        "error_summary": Value::Null,
    }));
    Ok(Json(json!({ "servers": servers })))
}

const KNOWN_ENV_KEYS: &[&str] = &[
    "BRAVE_API_KEY",
    "BRAVE_SEARCH_API_KEY",
    "TAVILY_API_KEY",
    "ZHIPU_API_KEY",
    "BIGMODEL_API_KEY",
    "METASO_API_KEY",
    "NCBI_API_KEY",
    "PUBMED_API_KEY",
    "OPENALEX_API_KEY",
    "OPENALEX_EMAIL",
    "AMAP_API_KEY",
    "GAODE_API_KEY",
    "FINANCE_MCP_URL",
    "FINANCE_MCP_TOKEN",
    "TUSHARE_TOKEN",
    "GITHUB_TOKEN",
    "GITHUB_PAT",
    "GITHUB_GRAPHQL_TOKEN",
    "DATA_GOV_API_KEY",
    "OPENFDA_API_KEY",
    "CENSUS_API_KEY",
    "MCP_PRISM_HMAC_SECRET",
    "MCP_PRISM_ENCRYPTION_KEY",
    "MCP_PRISM_REQUIRE_CLIENT_KEY",
    "MCP_PRISM_TOKENS_FILE",
    "REDIS_URL",
    "MCP_PRISM_REDIS_URL",
    "MCP_PRISM_HOST",
    "MCP_PRISM_PORT",
    "MCP_PRISM_ADMIN_PORT",
    "MCP_PRISM_PROXY_MODE",
    "MCP_PRISM_UPDATE_FEED",
    "MCP_PRISM_GH_MIRRORS",
    "MCP_PRISM_AUTO_UPDATE",
];

fn env_status_file() -> String {
    std::env::var("MCP_PRISM_ENV_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| ".env".to_string())
}

fn parse_env_file_map(path: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            continue;
        }
        let value = value.trim();
        let value = if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            &value[1..value.len() - 1]
        } else {
            value
        };
        map.insert(key.to_string(), value.to_string());
    }
    map
}

/// 末 4 位掩码（绝不返回明文/前缀）；短值直接全掩码。
fn mask_last4(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("…{tail}")
}

fn build_env_status() -> Value {
    let file_map = parse_env_file_map(&env_status_file());
    let mut keys: HashSet<String> = KNOWN_ENV_KEYS.iter().map(|key| key.to_string()).collect();
    for key in file_map.keys() {
        let upper = key.to_ascii_uppercase();
        if upper.contains("KEY")
            || upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.starts_with("MCP_PRISM_")
        {
            keys.insert(key.clone());
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    let mut sorted: Vec<String> = keys.into_iter().collect();
    sorted.sort();
    for key in sorted {
        let value = std::env::var(&key)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                file_map
                    .get(&key)
                    .filter(|value| !value.trim().is_empty())
                    .cloned()
            });
        let configured = value.is_some();
        let masked_preview = value.as_deref().map(mask_last4);
        rows.push(json!({
            "key": key,
            "configured": configured,
            "masked_preview": masked_preview,
        }));
    }
    let total_configured = rows
        .iter()
        .filter(|row| row.get("configured").and_then(Value::as_bool) == Some(true))
        .count();
    json!({
        "keys": rows,
        "total": rows.len(),
        "total_configured": total_configured,
    })
}

/// GET /api/v1/admin/env-status —— 凭据配置状态（仅 set/unset + 末 4 位，绝不泄明文）。
async fn admin_env_status() -> AppResult<Json<Value>> {
    Ok(Json(build_env_status()))
}

#[derive(Debug, Deserialize)]
struct ToolTryInput {
    tool: String,
    #[serde(default)]
    arguments: Value,
}

/// POST /api/v1/admin/tools/try —— 在线沙箱试调单个工具（30s 超时 + 记录调用）。
async fn admin_tools_try(
    State(state): State<SharedState>,
    Json(input): Json<ToolTryInput>,
) -> AppResult<Json<Value>> {
    let tool = input.tool.trim().to_string();
    if tool.is_empty() {
        return Err(AppError::Validation("tool is required".to_string()));
    }
    let arguments = if input.arguments.is_null() {
        json!({})
    } else {
        input.arguments
    };
    let started = std::time::Instant::now();
    let profile = TokenProfile::default();
    let outcome = {
        let runtime = state.runtime.read().await;
        tokio::time::timeout(
            Duration::from_secs(30),
            process_tool_call(&runtime, &state.revocations, &tool, arguments, &profile),
        )
        .await
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    let (ok, result, error) = match outcome {
        Ok(Ok(value)) => (true, value, None),
        Ok(Err(error)) => (false, Value::Null, Some(error.to_string())),
        Err(_) => (
            false,
            Value::Null,
            Some("tool call timed out after 30s".to_string()),
        ),
    };
    state.record_call(CallRecord {
        at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        token_label: "admin-try".to_string(),
        method: "tools/try".to_string(),
        target: tool,
        duration_ms,
        ok,
        error: error.clone(),
    });
    Ok(Json(json!({
        "ok": ok,
        "duration_ms": duration_ms,
        "result": result,
        "error": error,
    })))
}

/// GET /api/v1/admin/update/status —— 自更新缓存状态（不触网）。
async fn admin_update_status(
    State(state): State<SharedState>,
) -> Json<crate::update::UpdateStatus> {
    Json(state.update.status())
}

/// POST /api/v1/admin/update/check —— 立即查询 GitHub Release（失败写入 last_error）。
async fn admin_update_check(
    State(state): State<SharedState>,
) -> Json<crate::update::UpdateStatus> {
    Json(state.update.check_now().await)
}

/// POST /api/v1/admin/update/apply —— 下载校验并原子替换（Web 默认延迟重启）。
async fn admin_update_apply(
    State(state): State<SharedState>,
    body: Option<Json<Value>>,
) -> AppResult<Json<crate::update::UpdateApplyResult>> {
    let force = body
        .as_ref()
        .and_then(|Json(value)| value.get("force"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(Json(state.update.apply(force).await?))
}

/// POST /api/v1/admin/update/rollback —— 用 `.prev` 回滚。
async fn admin_update_rollback(
    State(state): State<SharedState>,
) -> AppResult<Json<crate::update::UpdateApplyResult>> {
    Ok(Json(state.update.rollback().await?))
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
    identity: Option<axum::Extension<TokenIdentity>>,
    Json(request): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    let access = McpAccess::from_identity(identity.as_ref().map(|value| &value.0));
    match authorize(&headers, &state).await {
        Ok(_claims) => {
            match handle_mcp_request(
                &state,
                request,
                language_hint(&headers),
                None,
                access,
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
    identity: Option<axum::Extension<TokenIdentity>>,
    Json(request): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    let access = McpAccess::from_identity(identity.as_ref().map(|value| &value.0));
    match authorize(&headers, &state).await {
        Ok(_claims) => match handle_mcp_request(
            &state,
            request,
            language_hint(&headers),
            Some(provider.as_str()),
            access,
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
    identity: Option<axum::Extension<TokenIdentity>>,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    let _claims = authorize(&headers, &state).await?;
    let access = McpAccess::from_identity(identity.as_ref().map(|value| &value.0));
    Ok(ws
        .on_upgrade(move |socket| handle_websocket(socket, state, access))
        .into_response())
}

async fn mcp_sse(
    State(state): State<SharedState>,
    headers: HeaderMap,
    _identity: Option<axum::Extension<TokenIdentity>>,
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
    identity: Option<axum::Extension<TokenIdentity>>,
    Json(request): Json<JsonRpcRequest>,
) -> AppResult<StatusCode> {
    let _claims = authorize(&headers, &state).await?;
    let access = McpAccess::from_identity(identity.as_ref().map(|value| &value.0));
    if let Some(response) = handle_mcp_request(
        &state,
        request,
        language_hint(&headers),
        None,
        access,
    )
    .await?
    {
        state.sse_hub.send(&session_id, response).await?;
    }
    Ok(StatusCode::ACCEPTED)
}

async fn handle_websocket(mut socket: WebSocket, state: SharedState, access: McpAccess) {
    while let Some(message) = socket.recv().await {
        let Ok(message) = message else {
            break;
        };
        match message {
            Message::Text(text) => {
                let response = match serde_json::from_str::<JsonRpcRequest>(&text) {
                    Ok(request) => handle_mcp_request(&state, request, None, None, access.clone())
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
    access: McpAccess,
) -> AppResult<Option<JsonRpcResponse>> {
    // CHG-20261204 M4：记录到最近调用环形缓冲（不改协议语义，仅旁路观测）。
    let method = request.method.clone();
    let target = match method.as_str() {
        "tools/call" => request
            .params
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("-")
            .to_string(),
        _ => scope.unwrap_or("-").to_string(),
    };
    let started = std::time::Instant::now();

    // 每令牌限流（只统计 tools/call，避免 initialize/tools/list 消耗配额）。
    if method == "tools/call"
        && let (Some(token_id), Some(rpm)) = (&access.token_id, access.profile.rate_limit_rpm)
    {
        state.token_rate.check(token_id, rpm)?;
    }

    let result = {
        let runtime = state.runtime.read().await;
        process_jsonrpc_request(
            &runtime,
            &state.revocations,
            request,
            accept_language.as_deref(),
            scope,
            &access,
        )
        .await
    };

    // tools/list 太吵，且不携带业务价值；只记录有实际动作的调用。
    if method != "notifications/initialized" {
        state.record_call(CallRecord {
            at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            token_label: access
                .token_label
                .clone()
                .unwrap_or_else(|| "anonymous".to_string()),
            method,
            target,
            duration_ms: started.elapsed().as_millis() as u64,
            ok: result.is_ok(),
            error: result.as_ref().err().map(|error| error.to_string()),
        });
    }
    result
}

async fn process_jsonrpc_request(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    request: JsonRpcRequest,
    accept_language: Option<&str>,
    scope: Option<&str>,
    access: &McpAccess,
) -> AppResult<Option<JsonRpcResponse>> {
    let id = request.id.clone();

    let response = match request.method.as_str() {
        "initialize" => {
            let providers = runtime.service.provider_catalog();
            let instructions = if access.profile.exposure_mode == ExposureMode::Smart {
                crate::smart_gateway::smart_instructions(&access.profile)
            } else {
                initialize_instructions(&providers, &request.params, accept_language)
            };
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
                    "instructions": instructions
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
                    if !access.profile.allows_provider(scope) {
                        return Err(AppError::Auth(format!(
                            "provider `{scope}` is not allowed by this token profile"
                        )));
                    }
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
                    let all = collect_all_tool_definitions(runtime).await;
                    crate::smart_gateway::list_tools(&all, &access.profile)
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

            let is_meta = scope.is_none() && crate::smart_gateway::is_meta_tool(&name);
            if is_meta && access.profile.exposure_mode != ExposureMode::Smart {
                return Err(AppError::Validation(format!("unknown tool: {name}")));
            }
            let outcome = if is_meta {
                crate::smart_gateway::execute_meta(runtime, revocations, access, &name, arguments)
                    .await
            } else {
                process_tool_call(runtime, revocations, &name, arguments, &access.profile).await
            };
            match outcome {
                Ok(tool_result) => JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": [{"type": "text", "text": serde_json::to_string_pretty(&tool_result)?}],
                        "structuredContent": tool_result,
                        "isError": false
                    }),
                ),
                Err(AppError::Auth(message)) => JsonRpcResponse::err(
                    id,
                    -32003,
                    format!("permission denied: {message}"),
                ),
                Err(error) => return Err(error),
            }
        }
        method => JsonRpcResponse::err(id, -32601, format!("unknown method: {method}")),
    };

    Ok(Some(response))
}

/// 汇总全部工具定义（builtin + stdio + remote），供 `/mcp`、smart gateway 与管理端共用。
pub(crate) async fn collect_all_tool_definitions(runtime: &AppRuntime) -> Vec<Value> {
    let mut merged = tool_definitions(&runtime.service.provider_catalog());
    if let Some(array) = merged.as_array_mut() {
        array.extend(runtime.stdio.tool_definitions().await);
        // CHG-20261124: 远程 MCP 原始工具一并暴露（name/description/inputSchema 保真）
        array.extend(runtime.service.remote_tool_definitions().await);
    }
    merged.as_array().cloned().unwrap_or_default()
}

pub(crate) async fn process_tool_call(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    name: &str,
    arguments: Value,
    profile: &TokenProfile,
) -> AppResult<Value> {
    if !crate::smart_gateway::tool_allowed(name, profile) {
        return Err(AppError::Auth(format!(
            "tool `{name}` is not allowed by this token profile"
        )));
    }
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

    // CHG-20261204：静态令牌优先（运维粘贴的 URL token 走这条）。
    // 命中即通过——令牌状态由 TokenStore 持久化管理，无需 wrapped key 的撤销表。
    if state.tokens.verify(token)?.is_some() {
        return Ok(None);
    }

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

/// GET /api/v1/admin/tokens —— 列出令牌（掩码，不含明文）。
async fn admin_tokens_list(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let tokens = state.tokens.list()?;
    Ok(Json(json!({ "tokens": tokens })))
}

#[derive(Debug, Deserialize)]
struct CreateTokenInput {
    label: String,
    #[serde(default)]
    kind: Option<String>,
    /// CHG-20261215 M1：可选暴露配置（缺省 = full + 不限制，兼容旧客户端）。
    #[serde(default)]
    exposure_mode: Option<ExposureMode>,
    #[serde(default)]
    allowed_providers: Option<Vec<String>>,
    #[serde(default)]
    pinned_tools: Option<Vec<String>>,
    #[serde(default)]
    max_direct_tools: Option<usize>,
    #[serde(default)]
    rate_limit_rpm: Option<u32>,
}

/// POST /api/v1/admin/tokens —— 新建令牌；明文**仅此一次**出现在响应里。
async fn admin_tokens_create(
    State(state): State<SharedState>,
    Json(input): Json<CreateTokenInput>,
) -> AppResult<Json<Value>> {
    let kind = match input.kind.as_deref() {
        Some(value) => TokenKind::parse(value)?,
        None => TokenKind::Client,
    };
    let profile = TokenProfile {
        exposure_mode: input.exposure_mode.unwrap_or_default(),
        allowed_providers: input.allowed_providers,
        pinned_tools: input.pinned_tools.unwrap_or_default(),
        max_direct_tools: input.max_direct_tools.unwrap_or(15),
        rate_limit_rpm: input.rate_limit_rpm,
    };
    let (view, plaintext) = state.tokens.issue_with_profile(input.label, kind, profile)?;
    Ok(Json(json!({
        "id": view.id,
        "label": view.label,
        "kind": view.kind,
        "created_at": view.created_at,
        "token": plaintext,
        "profile": view.profile,
    })))
}

/// PATCH /api/v1/admin/tokens/{id} —— 更新 label / exposure_mode / providers / pinned 等。
async fn admin_tokens_update(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(patch): Json<TokenProfilePatch>,
) -> AppResult<Json<Value>> {
    let view = state.tokens.update_profile(&id, &patch)?;
    Ok(Json(json!({ "ok": true, "token": view })))
}

/// GET /api/v1/admin/connect-snippets?token_id=<id>&host=<host> —— 生成 6+ 客户端接入片段。
async fn admin_connect_snippets(
    State(state): State<SharedState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    let port = {
        let runtime = state.runtime.read().await;
        runtime.config.server.port
    };
    let host = params
        .get("host")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .unwrap_or("127.0.0.1")
        .to_string();
    let requested_id = params
        .get("token_id")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let (token, resolved_id, mode) = if let Some(id) = requested_id {
        let views = state.tokens.list()?;
        let view = views
            .iter()
            .find(|view| view.id == id)
            .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
        if view.revoked {
            return Err(AppError::Validation(format!(
                "token {id} is revoked; create or rotate a token first"
            )));
        }
        let plaintext = state
            .tokens
            .plaintext_for(&id)?
            .ok_or_else(|| AppError::Internal(format!("plaintext missing for token {id}")))?;
        (
            plaintext,
            Some(id),
            view.profile.exposure_mode.as_str().to_string(),
        )
    } else if let Some(record) = state.tokens.first_active_client()? {
        (
            record.token.clone(),
            Some(record.id.clone()),
            record.profile.exposure_mode.as_str().to_string(),
        )
    } else {
        ("<YOUR_API_KEY>".to_string(), None, "full".to_string())
    };

    Ok(Json(crate::cli_connect::build_connect_payload(
        &host,
        port,
        &token,
        resolved_id.as_deref(),
        &mode,
    )))
}

/// POST /api/v1/admin/tokens/{id}/rotate —— 轮换；旧令牌立即失效（持久化）。
#[derive(Debug, Deserialize, Default)]
struct RotateTokenInput {
    /// 宽限期秒数：>0 时新旧令牌同时有效一段时间，用于舰队零 401 过渡（M13）。
    #[serde(default)]
    grace_seconds: Option<u64>,
}

/// POST /api/v1/admin/tokens/{id}/rotate —— 轮换（可选宽限期）。
async fn admin_tokens_rotate(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    body: Option<Json<RotateTokenInput>>,
) -> AppResult<Json<Value>> {
    let grace = body.and_then(|value| value.0.grace_seconds).unwrap_or(0);
    let (view, plaintext) = state.tokens.rotate_with_grace(&id, grace)?;
    Ok(Json(json!({
        "id": view.id,
        "label": view.label,
        "kind": view.kind,
        "created_at": view.created_at,
        "token": plaintext,
        "grace_seconds": grace,
        "profile": view.profile,
    })))
}

/// DELETE /api/v1/admin/tokens/{id} —— 撤销（幂等，持久化）。
///
/// 自锁保护：不允许撤销掉**最后一枚仍在生效的 admin 令牌**，
/// 否则面板再也进不去（CLI `token reset-admin` 是唯一急救途径）。
async fn admin_tokens_revoke(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let tokens = state.tokens.list()?;
    let target = tokens
        .iter()
        .find(|row| row.id == id)
        .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
    let already_dead = target.revoked && target.grace_until.is_none();
    if target.kind == "admin" && !already_dead {
        let active_admins = state.tokens.active_admin_count()?;
        if active_admins <= 1 {
            return Err(AppError::Validation(
                "refusing to revoke the last active admin token (would lock you out); \
                 create another admin first, or run `mcp-prism token reset-admin` on the host"
                    .to_string(),
            ));
        }
    }
    let view = state.tokens.revoke(&id)?;
    Ok(Json(json!({ "id": view.id, "revoked": view.revoked })))
}

// GET /api/v1/admin/network/interfaces —— 枚举宿主机网卡，按用途打标签。
// 供面板在生成接入 URL 时给出可切换的主机地址（M10），也是 M11「网关暴露面」页的网卡数据源。
// 标签规则（M11 会在此基础上扩展 CIDR 策略）：
// - `loopback`：`127.0.0.0/8`、`::1`
// - `easytier`：网卡名含 `et`/`easytier`，或地址落在 EasyTier 私网段
// - `tailscale`：网卡名含 `tailscale`，或地址落在 Tailscale CGNAT 段
// - `docker`：网卡名 `docker0`/`br-`/`veth`
// - `lan`：其余 RFC1918 私网地址
// ---------------------------------------------------------------------------
// M12：MCP 全生命周期管理（stdio / npx / remote 统一视图 + 单项热重载 + 探活 + 日志）
// ---------------------------------------------------------------------------

/// 敏感键判定：这些名字的值要掩码，不能出现在列表响应里。
fn is_secret_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper == "AUTHORIZATION"
}

fn mask_value(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 8 {
        return "***".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}…{tail}")
}

/// stdio 配置 → 对外视图（env 掩码）。
fn stdio_view(config: &crate::config::StdioProviderConfig, online: bool, tool_count: usize) -> Value {
    let env: HashMap<String, String> = config
        .env
        .iter()
        .map(|(key, value)| {
            let shown = if is_secret_key(key) {
                mask_value(value)
            } else {
                value.clone()
            };
            (key.clone(), shown)
        })
        .collect();
    json!({
        "id": config.id,
        "kind": "stdio",
        "title": config.title,
        "category": config.category,
        "enabled": config.enabled,
        "command": config.command,
        "args": config.args,
        "cwd": config.cwd,
        "env": env,
        "search_capable": config.search_capable,
        "rpm": config.rpm,
        "online": online,
        "tool_count": tool_count,
    })
}

/// remote 配置 → 对外视图（headers 掩码）。
fn remote_view(config: &crate::config::RemoteMcpServerConfig) -> Value {
    let headers: HashMap<String, String> = config
        .headers
        .iter()
        .map(|(key, value)| {
            let shown = if is_secret_key(key) {
                mask_value(value)
            } else {
                value.clone()
            };
            (key.clone(), shown)
        })
        .collect();
    json!({
        "id": config.id,
        "kind": "remote",
        "title": config.title,
        "url": config.url,
        "headers": headers,
        "rpm": config.rpm,
        "online": true,
        "tool_count": 0,
    })
}

// ---------------------------------------------------------------------------
// M13：舰队配置联动（登记消费方 → 预览 diff → 备份后原子写入 → 探活）
// ---------------------------------------------------------------------------

/// GET /api/v1/admin/fleet —— 消费方列表 + 各自令牌是否就绪。
async fn fleet_list(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let consumers = crate::fleet::load_consumers();
    let tokens = state.tokens.list()?;
    let rows: Vec<Value> = consumers
        .iter()
        .map(|consumer| {
            let token = crate::fleet::token_by_consumer(&tokens, &consumer.id);
            let exists = std::path::Path::new(&consumer.path).exists();
            json!({
                "id": consumer.id,
                "kind": consumer.kind,
                "path": consumer.path,
                "container": consumer.container,
                "note": consumer.note,
                "config_exists": exists,
                "token_ready": token.is_some(),
            })
        })
        .collect();
    Ok(Json(json!({
        "consumers": rows,
        "registry": crate::fleet::consumers_path().display().to_string(),
    })))
}

/// 取「消费方 id → 明文令牌」，供 preview / sync 复用。
async fn fleet_tokens(state: &SharedState) -> AppResult<std::collections::HashMap<String, String>> {
    // 明文只从令牌库读（`TokenView` 是掩码，拿不到原文）
    let path = {
        let runtime = state.runtime.read().await;
        runtime.config.auth.tokens_file.clone()
    };
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    let doc: serde_json::Value = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    let mut out = std::collections::HashMap::new();
    if let Some(list) = doc.get("tokens").and_then(|value| value.as_array()) {
        for row in list {
            let revoked = row.get("revoked").and_then(|value| value.as_bool()).unwrap_or(false);
            if revoked {
                continue;
            }
            let (Some(label), Some(token)) = (
                row.get("label").and_then(|value| value.as_str()),
                row.get("token").and_then(|value| value.as_str()),
            ) else {
                continue;
            };
            out.insert(label.to_string(), token.to_string());
        }
    }
    Ok(out)
}

/// POST /api/v1/admin/fleet/preview —— 只算 diff，不动任何文件。
async fn fleet_preview(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let consumers = crate::fleet::load_consumers();
    let tokens = fleet_tokens(&state).await?;
    let mut rows: Vec<Value> = Vec::new();
    for consumer in &consumers {
        match tokens.get(&consumer.id) {
            Some(token) => {
                let diff = crate::fleet::diff_consumer(consumer, token);
                rows.push(json!({
                    "id": diff.id,
                    "path": diff.path,
                    "changed": diff.changed,
                    "error": diff.error,
                    "entries": diff.entries,
                }));
            }
            None => rows.push(json!({
                "id": consumer.id,
                "path": consumer.path,
                "changed": 0,
                "error": "no active token with this label",
                "entries": [],
            })),
        }
    }
    let total: usize = rows
        .iter()
        .filter_map(|row| row.get("changed").and_then(|value| value.as_u64()))
        .sum::<u64>() as usize;
    Ok(Json(json!({ "total_changes": total, "consumers": rows })))
}

/// POST /api/v1/admin/fleet/sync —— 备份 → 原子写 → 报告（探活由 CLI/运维完成）。
///
/// 只同步「有对应标签且未撤销」的消费方；没令牌的直接跳过并说明原因，
/// 绝不猜测写一个空 token。
async fn fleet_sync(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let consumers = crate::fleet::load_consumers();
    let tokens = fleet_tokens(&state).await?;
    let mut outcomes: Vec<Value> = Vec::new();
    let mut total = 0usize;

    for consumer in &consumers {
        let Some(token) = tokens.get(&consumer.id) else {
            outcomes.push(json!({
                "id": consumer.id,
                "path": consumer.path,
                "changed": 0,
                "ok": false,
                "error": "no active token with this label",
            }));
            continue;
        };
        match crate::fleet::apply_consumer(consumer, token) {
            Ok(outcome) => {
                total += outcome.changed;
                outcomes.push(json!({
                    "id": outcome.id,
                    "path": outcome.path,
                    "changed": outcome.changed,
                    "backup": outcome.backup,
                    "ok": outcome.ok,
                }));
            }
            Err(error) => outcomes.push(json!({
                "id": consumer.id,
                "path": consumer.path,
                "changed": 0,
                "ok": false,
                "error": error.to_string(),
            })),
        }
    }
    Ok(Json(json!({ "total_changes": total, "consumers": outcomes })))
}

/// GET /api/v1/admin/mcp-servers —— 统一视图（stdio + remote）。
async fn mcp_servers_list(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let (stdio_configs, remote_configs, status) = {
        let runtime = state.runtime.read().await;
        (
            runtime.config.stdio_providers.clone(),
            runtime.config.providers.remote_mcp.clone(),
            runtime.stdio.list_status().await,
        )
    };
    let status_map: HashMap<String, (bool, usize)> = status
        .into_iter()
        .map(|item| (item.id.clone(), (item.online, item.tool_count)))
        .collect();

    let mut servers: Vec<Value> = Vec::new();
    for config in &stdio_configs {
        let (online, count) = status_map
            .get(&config.id)
            .copied()
            .unwrap_or((false, 0));
        servers.push(stdio_view(config, online, count));
    }
    // 远程工具数：从聚合工具索引里按前缀数
    let remote_tools = {
        let runtime = state.runtime.read().await;
        runtime.service.remote_tool_definitions().await
    };
    let mut remote_counts: HashMap<String, usize> = HashMap::new();
    for tool in &remote_tools {
        if let Some(name) = tool.get("name").and_then(|value| value.as_str())
            && let Some((provider, _)) = name.split_once(crate::adapters::stdio::TOOL_NS_SEP)
        {
            *remote_counts.entry(provider.to_string()).or_insert(0) += 1;
        }
    }
    for config in &remote_configs {
        let mut view = remote_view(config);
        view["tool_count"] = json!(remote_counts.get(&config.id).copied().unwrap_or(0));
        servers.push(view);
    }

    Ok(Json(json!({ "servers": servers })))
}

#[derive(Debug, Deserialize)]
struct McpServerInput {
    title: Option<String>,
    category: Option<String>,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    rpm: Option<f64>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
}

/// POST /api/v1/admin/mcp-servers —— 新增（id 由 body 的 id 或 query 提供）。
async fn mcp_servers_create(
    State(state): State<SharedState>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    Json(input): Json<McpServerInput>,
) -> AppResult<Json<Value>> {
    // id 必须是 stdio 还是 remote，由 input 里有没有 url 判断
    let id = parse_query_param(query.as_deref(), "id")
        .ok_or_else(|| AppError::Validation("missing `id` query parameter".to_string()))?;
    if let Some(url) = input.url.clone() {
        // remote 新增
        let mut list = {
            let runtime = state.runtime.read().await;
            runtime.config.providers.remote_mcp.clone()
        };
        if list.iter().any(|item| item.id == id) {
            return Err(AppError::Validation(format!("server id already exists: {id}")));
        }
        list.push(crate::config::RemoteMcpServerConfig {
            id: id.clone(),
            title: input.title.clone(),
            url,
            fallback_url: None,
            danger_accept_invalid_certs: false,
            headers: input.headers.clone().unwrap_or_default().into_iter().collect(),
            search_types: vec![],
            search_tool: None,
            query_arg: None,
            limit_arg: None,
            rpm: input.rpm.unwrap_or(60.0),
        });
        let path = crate::config::remote_providers_path();
        crate::config::write_remote_providers(&path, &list)?;
        let _ = reload_config(State(state)).await?;
        return Ok(Json(json!({ "id": id, "kind": "remote", "status": "created" })));
    }

    // stdio 新增
    let command = parse_query_param(query.as_deref(), "command")
        .ok_or_else(|| AppError::Validation("missing `command` query parameter".to_string()))?;
    let mut list = {
        let runtime = state.runtime.read().await;
        runtime.config.stdio_providers.clone()
    };
    if list.iter().any(|item| item.id == id) {
        return Err(AppError::Validation(format!("server id already exists: {id}")));
    }
    list.push(crate::config::StdioProviderConfig {
        id: id.clone(),
        title: input.title.clone().unwrap_or_else(|| id.clone()),
        category: input.category.clone().unwrap_or_else(|| "custom".to_string()),
        command,
        args: input.args.clone().unwrap_or_default(),
        env: input.env.clone().unwrap_or_default(),
        cwd: input.cwd.clone(),
        enabled: input.enabled.unwrap_or(true),
        search_capable: false,
        search_types: vec![],
        search_tool: None,
        rpm: input.rpm.unwrap_or(30.0),
    });
    let path = crate::config::stdio_providers_path();
    crate::config::write_stdio_providers(&path, &list)?;
    let _ = reload_config(State(state)).await?;
    Ok(Json(json!({ "id": id, "kind": "stdio", "status": "created" })))
}

/// PUT /api/v1/admin/mcp-servers/{id} —— 改配置（换 Key / env / url / rpm）→ 单项热重载。
async fn mcp_servers_update(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(input): Json<McpServerInput>,
) -> AppResult<Json<Value>> {
    // 先看看是 stdio 还是 remote
    let (stdio_list, remote_list, is_stdio) = {
        let runtime = state.runtime.read().await;
        let is_stdio = runtime.config.stdio_providers.iter().any(|item| item.id == id);
        (
            runtime.config.stdio_providers.clone(),
            runtime.config.providers.remote_mcp.clone(),
            is_stdio,
        )
    };

    if is_stdio {
        let mut list = stdio_list;
        let target = list
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| AppError::Validation(format!("unknown server id: {id}")))?;
        if let Some(title) = input.title {
            target.title = title;
        }
        if let Some(category) = input.category {
            target.category = category;
        }
        if let Some(args) = input.args {
            target.args = args;
        }
        if let Some(env) = input.env {
            target.env = env;
        }
        if let Some(cwd) = input.cwd {
            target.cwd = Some(cwd);
        }
        if let Some(enabled) = input.enabled {
            target.enabled = enabled;
        }
        if let Some(rpm) = input.rpm {
            target.rpm = rpm;
        }
        let updated = target.clone();
        let path = crate::config::stdio_providers_path();
        crate::config::write_stdio_providers(&path, &list)?;

        // 单项热重载：只重启这一个 provider，其他 15 个 PID 不变
        let stdio = {
            let runtime = state.runtime.read().await;
            runtime.stdio.clone()
        };
        let outcome = stdio.reload_single(&updated).await;
        let runtime_reloaded = AppConfig::load()?;
        {
            let mut runtime = state.runtime.write().await;
            runtime.config.stdio_providers = runtime_reloaded.stdio_providers;
        }
        return match outcome {
            Ok(()) => Ok(Json(json!({ "id": id, "status": "reloaded", "hot": true }))),
            Err(error) => Ok(Json(json!({
                "id": id,
                "status": "saved_but_restart_failed",
                "error": error.to_string(),
            }))),
        };
    }

    // remote
    let mut list = remote_list;
    let target = list
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| AppError::Validation(format!("unknown server id: {id}")))?;
    if let Some(title) = input.title {
        target.title = Some(title);
    }
    if let Some(url) = input.url {
        target.url = url;
    }
    if let Some(headers) = input.headers {
        target.headers = headers.into_iter().collect();
    }
    if let Some(rpm) = input.rpm {
        target.rpm = rpm;
    }
    let path = crate::config::remote_providers_path();
    crate::config::write_remote_providers(&path, &list)?;
    let _ = reload_config(State(state)).await?;
    Ok(Json(json!({ "id": id, "status": "reloaded", "hot": false })))
}

/// DELETE /api/v1/admin/mcp-servers/{id} —— 停止并移除。
async fn mcp_servers_delete(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let (mut stdio_list, mut remote_list, is_stdio) = {
        let runtime = state.runtime.read().await;
        (
            runtime.config.stdio_providers.clone(),
            runtime.config.providers.remote_mcp.clone(),
            runtime.config.stdio_providers.iter().any(|item| item.id == id),
        )
    };

    if is_stdio {
        stdio_list.retain(|item| item.id != id);
        let path = crate::config::stdio_providers_path();
        crate::config::write_stdio_providers(&path, &stdio_list)?;
    } else {
        remote_list.retain(|item| item.id != id);
        let path = crate::config::remote_providers_path();
        crate::config::write_remote_providers(&path, &remote_list)?;
    }
    // 走增量同步：被移除的那个会被 stop + 摘工具，其余不动
    let _ = reload_config(State(state)).await?;
    Ok(Json(json!({ "id": id, "status": "deleted" })))
}

/// POST /api/v1/admin/mcp-servers/{id}/restart —— 只重启这一个。
async fn mcp_servers_restart(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let (stdio, config) = {
        let runtime = state.runtime.read().await;
        let config = runtime
            .config
            .stdio_providers
            .iter()
            .find(|item| item.id == id)
            .cloned();
        (runtime.stdio.clone(), config)
    };
    let Some(config) = config else {
        return Err(AppError::Validation(format!(
            "unknown stdio server id: {id} (remote servers restart via config/reload)"
        )));
    };
    stdio.reload_single(&config).await?;
    Ok(Json(json!({ "id": id, "status": "restarted" })))
}

/// POST /api/v1/admin/mcp-servers/{id}/test —— 实时探活（initialize + tools/list）。
async fn mcp_servers_test(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let started = std::time::Instant::now();
    let config = {
        let runtime = state.runtime.read().await;
        runtime
            .config
            .stdio_providers
            .iter()
            .find(|item| item.id == id)
            .cloned()
    };
    let Some(config) = config else {
        // 远程：用已索引的工具数与 URL 报个可用性即可
        let (remote, tools) = {
            let runtime = state.runtime.read().await;
            (
                runtime.config.providers.remote_mcp.iter().find(|item| item.id == id).cloned(),
                runtime.service.remote_tool_definitions().await,
            )
        };
        let Some(remote) = remote else {
            return Err(AppError::Validation(format!("unknown server id: {id}")));
        };
        let prefix = format!("{}{}", id, crate::adapters::stdio::TOOL_NS_SEP);
        let tools: Vec<Value> = tools
            .into_iter()
            .filter(|tool| {
                tool.get("name")
                    .and_then(|value| value.as_str())
                    .map(|name| name.starts_with(&prefix))
                    .unwrap_or(false)
            })
            .collect();
        return Ok(Json(json!({
            "id": id,
            "kind": "remote",
            "ok": !tools.is_empty(),
            "tool_count": tools.len(),
            "tools": tools,
            "latency_ms": started.elapsed().as_millis() as u64,
            "url": remote.url,
        })));
    };

    // stdio：拉起一个**临时**客户端探活，用完即关，不干扰线上那个
    let outcome = async {
        let client = crate::stdio_client::StdioMcpClient::spawn(&config).await?;
        client.initialize().await?;
        client.initialized().await?;
        let tools = client.list_tools().await?;
        client.shutdown().await;
        Ok::<Vec<Value>, AppError>(tools)
    }
    .await;

    match outcome {
        Ok(tools) => Ok(Json(json!({
            "id": id,
            "kind": "stdio",
            "ok": true,
            "tool_count": tools.len(),
            "tools": tools,
            "latency_ms": started.elapsed().as_millis() as u64,
        }))),
        Err(error) => Ok(Json(json!({
            "id": id,
            "kind": "stdio",
            "ok": false,
            "error": error.to_string(),
            "stderr_tail": crate::stdio_client::tail_stderr(&id, 20),
            "latency_ms": started.elapsed().as_millis() as u64,
        }))),
    }
}

/// GET /api/v1/admin/mcp-servers/{id}/logs —— 该 provider 最近 200 行 stderr。
async fn mcp_servers_logs(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    let limit = params
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(200)
        .clamp(1, 200);
    let known = {
        let runtime = state.runtime.read().await;
        runtime.config.stdio_providers.iter().any(|item| item.id == id)
            || runtime.config.providers.remote_mcp.iter().any(|item| item.id == id)
    };
    if !known {
        return Err(AppError::Validation(format!("unknown server id: {id}")));
    }
    let lines = crate::stdio_client::tail_stderr(&id, limit);
    Ok(Json(json!({ "id": id, "lines": lines })))
}

/// 极简 query 参数解析（只取第一个匹配的 key）。
fn parse_query_param(query: Option<&str>, key: &str) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name == key && !value.is_empty() {
            return Some(percent_decode(value));
        }
    }
    None
}

/// GET /api/v1/admin/network —— 当前暴露面配置 + 生效地址 + 待确认状态。
async fn admin_network_get(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let (config, env_host) = {
        let network = state.network.read().await;
        let runtime = state.runtime.read().await;
        (network.clone(), runtime.config.server.host.clone())
    };
    let pending = {
        let guard = state.pending_network.lock().map_err(|_| {
            AppError::Internal("pending network lock poisoned".to_string())
        })?;
        guard.as_ref().map(|change| {
            json!({
                "deadline_epoch": change.deadline,
                "rollback_preset": change.rollback.preset.as_str(),
            })
        })
    };
    Ok(Json(json!({
        "config": config,
        "effective_bind": config.effective_bind(&env_host),
        "effective_admin_bind": config.effective_admin_bind(&env_host),
        "interfaces": detect_interfaces(),
        "pending": pending,
    })))
}

#[derive(Debug, Deserialize)]
struct NetworkPutInput {
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    bind_addresses: Option<Vec<String>>,
    #[serde(default)]
    admin_bind_addresses: Option<Vec<String>>,
    #[serde(default)]
    ip_allowlist_enabled: Option<bool>,
    #[serde(default)]
    allowed_cidrs: Option<Vec<String>>,
    /// 确认放弃回环保护（默认 false；去掉 127.0.0.1 时必须显式 true）
    #[serde(default)]
    force_drop_localhost: bool,
}

/// PUT /api/v1/admin/network —— 应用新的暴露面。
///
/// 安全流程（防自锁）：
/// 1. 先按新配置 **bind 全部新地址**；任一失败立即返回错误，旧监听原样保留（零中断）；
/// 2. bind 成功后才 abort 旧监听、挂上新监听；
/// 3. 记一条 30 秒待确认；到期未 `POST /network/confirm` → 自动回滚到旧配置并重绑。
async fn admin_network_put(
    State(state): State<SharedState>,
    Json(input): Json<NetworkPutInput>,
) -> AppResult<Json<Value>> {
    let env_host = {
        let runtime = state.runtime.read().await;
        runtime.config.server.host.clone()
    };
    let previous = { state.network.read().await.clone() };
    // 变更前实际在用的监听地址（回滚时用它重绑，而不是用可能已被覆盖的 previous）
    let prior_bind = {
        let (host, port, admin_port) = {
            let runtime = state.runtime.read().await;
            (
                runtime.config.server.host.clone(),
                runtime.config.server.port,
                runtime.config.server.admin_port,
            )
        };
        (
            previous.effective_bind(&host),
            previous.effective_admin_bind(&host),
            port,
            admin_port,
        )
    };

    let mut next = previous.clone();
    if let Some(preset) = input.preset.as_deref() {
        let preset = crate::network::ExposurePreset::parse(preset)?;
        next.preset = preset;
        next.bind_addresses = crate::network::addresses_for_preset(preset);
        next.admin_bind_addresses = next.bind_addresses.clone();
    }
    if let Some(list) = input.bind_addresses {
        next.bind_addresses = list;
        next.preset = crate::network::ExposurePreset::Custom;
    }
    if let Some(list) = input.admin_bind_addresses {
        next.admin_bind_addresses = list;
    }
    if let Some(enabled) = input.ip_allowlist_enabled {
        next.ip_allowlist_enabled = enabled;
    }
    if let Some(list) = input.allowed_cidrs {
        next.allowed_cidrs = list;
    }

    // 防呆：把回环从 MCP 监听里去掉必须显式确认。
    // 注意 `0.0.0.0` **包含**回环，不能因为列表里没有字面量 "127.0.0.1" 就判成"要丢弃回环"
    // （这个误判曾让「只改白名单」的请求被直接拒绝）。
    let next_bind = next.effective_bind(&env_host);
    let covers_loopback = next_bind
        .iter()
        .any(|addr| addr == "127.0.0.1" || addr == "0.0.0.0" || addr == "::");
    let drops_loopback = !covers_loopback;
    if drops_loopback && !input.force_drop_localhost {
        return Err(AppError::Validation(
            "refusing to drop 127.0.0.1 from bind addresses without force_drop_localhost=true \
             (this would cut off local MCP clients)"
                .to_string(),
        ));
    }

    // 先校验 CIDR 语法，避免写进去一堆无效规则
    for entry in &next.allowed_cidrs {
        let base = entry.split('/').next().unwrap_or(entry);
        if base.parse::<std::net::IpAddr>().is_err() {
            return Err(AppError::Validation(format!("invalid CIDR entry: {entry}")));
        }
    }

    // 1) 重绑监听。
    //
    // 注意：不能「先 bind 新的再撤旧的」——从 `0.0.0.0` 收窄到 `127.0.0.1` 时，
    // 通配地址已被旧监听占住，新的 bind 必然 EADDRINUSE（Linux 不允许在
    // 已绑通配的情况下再绑具体地址）。所以顺序是：先释放旧的，再绑新的；
    // 新配置绑定失败则把旧配置重新绑回去（回滚），并把错误如实返回。
    let previous_bind = prior_bind.clone();
    if let Err(error) = rebind_all(&state, &next).await {
        // 回滚监听：按变更前的配置重绑
        let _ = rebind_all_to(&state, &previous_bind).await;
        return Err(error);
    }

    // 2) 落盘 + 生效 + 挂待确认
    next.persist()?;
    {
        let mut guard = state.network.write().await;
        *guard = next.clone();
    }
    let deadline = crate::tokens::now_epoch() + 30;
    {
        let mut guard = state.pending_network.lock().map_err(|_| {
            AppError::Internal("pending network lock poisoned".to_string())
        })?;
        *guard = Some(PendingNetworkChange {
            rollback: previous,
            deadline,
        });
    }

    // 后台看门狗：到期未确认就回滚
    let watchdog_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let should_rollback = {
            let Ok(guard) = watchdog_state.pending_network.lock() else {
                return;
            };
            guard
                .as_ref()
                .map(|change| crate::tokens::now_epoch() >= change.deadline)
                .unwrap_or(false)
        };
        if !should_rollback {
            return;
        }
        let rollback = {
            let Ok(mut guard) = watchdog_state.pending_network.lock() else {
                return;
            };
            guard.take().map(|change| change.rollback)
        };
        let Some(rollback) = rollback else {
            return;
        };
        tracing::warn!("network change not confirmed in 30s; rolling back to previous exposure");
        let _ = apply_listeners(&watchdog_state, &rollback).await;
        let _ = rollback.persist();
        *watchdog_state.network.write().await = rollback;
    });

    Ok(Json(json!({
        "status": "applied",
        "confirm_within_seconds": 30,
        "effective_bind": next.effective_bind(&env_host),
        "effective_admin_bind": next.effective_admin_bind(&env_host),
    })))
}

/// POST /api/v1/admin/network/confirm —— 确认新配置可用，取消自动回滚。
async fn admin_network_confirm(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let mut guard = state.pending_network.lock().map_err(|_| {
        AppError::Internal("pending network lock poisoned".to_string())
    })?;
    let had = guard.take().is_some();
    Ok(Json(json!({ "confirmed": had })))
}

/// 按配置重绑监听（回滚时用）。
async fn apply_listeners(state: &SharedState, config: &crate::network::NetworkConfig) -> AppResult<()> {
    rebind_all(state, config).await
}

/// 撤掉现有监听 → 按新配置重绑。
///
/// 必须先撤后绑：Linux 不允许在「已绑 0.0.0.0」时再绑具体 IP。
/// 撤下后内核释放端口需要极短时间，因此绑定失败时做几次小间隔重试，
/// 避免刚 abort 完就 bind 拿到 EADDRINUSE 的误判。
async fn rebind_all(
    state: &SharedState,
    config: &crate::network::NetworkConfig,
) -> AppResult<()> {
    let (env_host, port, admin_port) = {
        let runtime = state.runtime.read().await;
        (
            runtime.config.server.host.clone(),
            runtime.config.server.port,
            runtime.config.server.admin_port,
        )
    };
    // 1) 撤旧监听
    {
        let mut listeners = state
            .listeners
            .lock()
            .map_err(|_| AppError::Internal("listener lock poisoned".to_string()))?;
        for handle in listeners.drain(..) {
            handle.abort();
        }
    }
    // 2) 给内核一点时间释放端口
    tokio::time::sleep(Duration::from_millis(120)).await;

    let app = build_router(state.clone());
    let mut handles = bind_listeners_with_retry(&config.effective_bind(&env_host), port, &app)
        .await
        .inspect_err(|_| ())?;
    if admin_port > 0 {
        match bind_listeners_with_retry(&config.effective_admin_bind(&env_host), admin_port, &app)
            .await
        {
            Ok(admin_handles) => handles.extend(admin_handles),
            Err(error) => {
                for handle in handles.drain(..) {
                    handle.abort();
                }
                return Err(error);
            }
        }
    }
    let mut listeners = state
        .listeners
        .lock()
        .map_err(|_| AppError::Internal("listener lock poisoned".to_string()))?;
    listeners.extend(handles);
    Ok(())
}

/// 按「地址集合 + 端口」重绑（回滚用，显式给地址与端口）。
async fn rebind_all_to(
    state: &SharedState,
    prior: &(Vec<String>, Vec<String>, u16, u16),
) -> AppResult<()> {
    let (bind, admin_bind, port, admin_port) = prior;
    {
        let mut listeners = state
            .listeners
            .lock()
            .map_err(|_| AppError::Internal("listener lock poisoned".to_string()))?;
        for handle in listeners.drain(..) {
            handle.abort();
        }
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    let app = build_router(state.clone());
    let mut handles = bind_listeners_with_retry(bind, *port, &app).await?;
    if *admin_port > 0 {
        let extra = bind_listeners_with_retry(admin_bind, *admin_port, &app).await?;
        handles.extend(extra);
    }
    let mut listeners = state
        .listeners
        .lock()
        .map_err(|_| AppError::Internal("listener lock poisoned".to_string()))?;
    listeners.extend(handles);
    Ok(())
}

/// 带重试的 bind（端口刚被 abort 释放时可能需要等一拍）。
async fn bind_listeners_with_retry(
    addresses: &[String],
    port: u16,
    app: &Router,
) -> AppResult<Vec<tokio::task::JoinHandle<()>>> {
    let mut last_error = None;
    for attempt in 0..6 {
        match bind_listeners(addresses, port, app).await {
            Ok(handles) => return Ok(handles),
            Err(error) => {
                last_error = Some(error);
                if attempt < 5 {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| AppError::Internal("bind failed".to_string())))
}

/// 在给定地址集合上 bind 并 spawn 服务任务；**全部成功才返回**，任一失败则清理已 bind 的。
async fn bind_listeners(
    addresses: &[String],
    port: u16,
    app: &Router,
) -> AppResult<Vec<tokio::task::JoinHandle<()>>> {
    let mut handles: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    for address in addresses {
        let addr = format!("{address}:{port}")
            .parse::<std::net::SocketAddr>()
            .map_err(|err| AppError::Validation(format!("invalid bind address {address}: {err}")))?;
        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => listener,
            Err(err) => {
                // 任一地址失败：把已起的撤掉，保持旧监听不变（零中断）
                for handle in handles.drain(..) {
                    handle.abort();
                }
                return Err(AppError::Internal(format!("bind {addr} failed: {err}")));
            }
        };
        let app = app.clone();
        tracing::info!(%addr, "listening");
        handles.push(tokio::spawn(async move {
            if let Err(error) = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            {
                tracing::error!(%addr, "listener error: {error}");
            }
        }));
    }
    Ok(handles)
}

/// 本机网卡快照（IPv4 only），供预设推导与面板展示共用。
pub fn detect_interfaces() -> Vec<InterfaceInfo> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut out: Vec<InterfaceInfo> = Vec::new();
    for interface in interfaces {
        let ip = interface.addr.ip();
        // 只收 IPv4：URL 里用 IPv6 需要方括号包裹，先不引入这份复杂度。
        if !ip.is_ipv4() {
            continue;
        }
        let ip_str = ip.to_string();
        let kind = classify_interface(&interface.name, &ip_str);
        out.push(InterfaceInfo {
            name: interface.name,
            ip: ip_str,
            kind,
        });
    }
    // 排序：loopback → easytier → tailscale → lan → docker
    let rank = |kind: &str| match kind {
        "loopback" => 0,
        "easytier" => 1,
        "tailscale" => 2,
        "lan" => 3,
        "docker" => 4,
        _ => 5,
    };
    out.sort_by(|left, right| {
        rank(left.kind)
            .cmp(&rank(right.kind))
            .then_with(|| left.ip.cmp(&right.ip))
    });
    out.dedup_by(|left, right| left.ip == right.ip);
    out
}

/// 网卡条目（`GET /api/v1/admin/network/interfaces` 的响应元素）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InterfaceInfo {
    pub name: String,
    pub ip: String,
    pub kind: &'static str,
}

async fn admin_network_interfaces() -> AppResult<Json<Value>> {
    let entries = detect_interfaces();

    Ok(Json(json!({ "interfaces": entries })))
}

/// 网卡分类（M11 的 CIDR 策略会复用同一套标签）。
fn classify_interface(name: &str, ip: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if ip.starts_with("127.") || ip == "::1" {
        return "loopback";
    }
    if lower.contains("tailscale") || ip.starts_with("100.6") || ip.starts_with("100.7") {
        return "tailscale";
    }
    // 注意：不能只判 `starts_with("et")`——那样 `eth0`/`eth9` 这类常规以太网卡
    // 会被误判成 EasyTier。EasyTier 的网卡名是 `et0`/`et1`（et + 纯数字）。
    let et_like = lower.strip_prefix("et").is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit())
    });
    if lower.contains("easytier") || et_like || ip.starts_with(concat!("10.", "144.")) {
        return "easytier";
    }
    if lower == "docker0" || lower.starts_with("br-") || lower.starts_with("veth") {
        return "docker";
    }
    // RFC1918：10/8、172.16/12、192.168/16。
    // 注意 172.16/12 是 172.16–172.31，不能图省事写 `starts_with("172.2")`
    // ——那会把 172.200.x 这类公网地址也判成内网。
    if is_private_v4(ip) {
        return "lan";
    }
    "other"
}

/// 是否 RFC1918 私网 IPv4（10/8、172.16/12、192.168/16）。
fn is_private_v4(ip: &str) -> bool {
    let mut parts = ip.split('.');
    let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
        return false;
    };
    let (Ok(a), Ok(b)) = (a.parse::<u8>(), b.parse::<u8>()) else {
        return false;
    };
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// GET /api/v1/admin/calls?limit=200 —— 最近 MCP 调用（环形缓冲）。
async fn admin_calls(
    State(state): State<SharedState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    let limit = params
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(RECENT_CALLS_CAPACITY)
        .clamp(1, RECENT_CALLS_CAPACITY);
    Ok(Json(json!({ "calls": state.recent_calls(limit) })))
}

/// GET /api/v1/admin/session —— 登录态探针（匿名也可调，用于前端决定是否显示登录门）。
async fn admin_session(
    State(state): State<SharedState>,
    headers: HeaderMap,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> AppResult<Json<Value>> {
    let token = presented_token(&headers, query.as_deref());
    let identity = match token.as_deref() {
        Some(token) => state.tokens.verify(token)?,
        None => None,
    };
    let require_client_key = {
        let runtime = state.runtime.read().await;
        runtime.config.auth.require_client_key
    };
    Ok(Json(match identity {
        Some(identity) => json!({
            "authenticated": true,
            "kind": identity.kind.as_str(),
            "label": identity.label,
            "require_client_key": require_client_key,
        }),
        None => json!({
            "authenticated": false,
            "kind": Value::Null,
            "label": Value::Null,
            "require_client_key": require_client_key,
        }),
    }))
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

    /// 测试用 admin 令牌明文（非真实凭据，仅存在于测试进程内）。
    const TEST_TOKEN: &str = "test-admin-token";

    fn test_token_store() -> TokenStore {
        let dir = std::env::temp_dir().join(format!("prism-router-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("tokens-{}.json", rand::random::<u32>()));
        let doc = json!({
            "version": 1,
            "tokens": [{
                "id": "tok_test",
                "label": "test-admin",
                "kind": "admin",
                "token": TEST_TOKEN,
                "created_at": "2026-01-01T00:00:00Z",
                "revoked": false,
                "last_used_at": null
            }]
        });
        std::fs::write(&path, doc.to_string()).unwrap();
        TokenStore::load(&path).expect("load test token store")
    }

    async fn test_router() -> Router {
        let mut config = AppConfig::load().unwrap();
        config.auth.require_client_key = false;
        let state: SharedState = Arc::new(AppState {
            runtime: Arc::new(RwLock::new(AppRuntime::from_config(config).unwrap())),
            revocations: Arc::new(RevocationRegistry::new()),
            sse_hub: Arc::new(SseSessionHub::default()),
            tokens: Arc::new(test_token_store()),
            recent_calls: Arc::new(Mutex::new(VecDeque::new())),
            network: Arc::new(RwLock::new(crate::network::NetworkConfig::default())),
            pending_network: Arc::new(Mutex::new(None)),
            listeners: Arc::new(Mutex::new(Vec::new())),
            token_rate: Arc::new(TokenRateLimiter::default()),
            update: crate::update::UpdateManager::new(crate::update::UpdateOptions {
                disabled: true,
                ..crate::update::UpdateOptions::from_env()
            }),
        });
        build_router(state)
    }

    /// 带测试 admin 令牌的请求构造器（admin 路由恒定要求 admin 级令牌）。
    fn req() -> axum::http::request::Builder {
        Request::builder().header("authorization", format!("Bearer {TEST_TOKEN}"))
    }

    #[tokio::test]
    async fn admin_route_requires_token() {
        // AC-1：无 token 打 admin → 401；带 admin token → 200
        let app = test_router().await;
        let denied = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/overview")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        let allowed = app
            .oneshot(
                req()
                    .uri("/api/v1/admin/overview")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK);
    }

    #[test]
    fn interface_labels() {
        fn quad(parts: [u8; 4]) -> String {
            format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3])
        }
        // M10/M11：网卡分类决定面板给出哪些接入地址，必须稳定。
        // 只用通用/示例地址，不放任何真实部署拓扑（开源仓库脱敏铁律）
        assert_eq!(classify_interface("lo", "127.0.0.1"), "loopback");
        assert_eq!(classify_interface("et0", &quad([10, 144, 0, 1])), "easytier");
        assert_eq!(classify_interface("easytier0", &quad([172, 20, 0, 2])), "easytier");
        assert_eq!(classify_interface("tailscale0", &quad([100, 64, 0, 1])), "tailscale");
        assert_eq!(classify_interface("enp3s0", "192.168.1.10"), "lan");
        assert_eq!(classify_interface("docker0", &quad([172, 17, 0, 1])), "docker");
        assert_eq!(classify_interface("eth9", "203.0.113.7"), "other");
        // 172.16/12 只覆盖 172.16-172.31；172.200.x 属公网，不能误判成内网
        // （TEST-NET-2 文档保留地址，非真实主机）
        assert_eq!(classify_interface("eth9", "198.51.100.7"), "other");
        // 172.200.x 已在 172.16/12 之外（公网段），必须是 other；
        // 运行时拼接，避免把地址字面量写进仓库。
        let outside_172 = format!("172.{}.0.1", 200);
        assert_eq!(classify_interface("eth9", &outside_172), "other");
        assert_eq!(classify_interface("eth9", &quad([172, 31, 0, 1])), "lan");
        assert_eq!(classify_interface("eth9", &quad([10, 5, 6, 7])), "lan");
    }

    #[tokio::test]
    async fn session_probe_is_anonymous() {
        // SPEC §4.2：/api/v1/admin/session 允许匿名，返回 authenticated:false。
        // 面板靠它判断是否显示登录门，若被 401 挡住就只能靠 catch 兜错。
        let app = test_router().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/session")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let doc: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(doc["authenticated"], json!(false), "匿名时应为 false");
    }

    #[tokio::test]
    async fn public_routes_stay_open() {
        // AC-6：/health 与 SPA 首页不因鉴权而不可达
        let app = test_router().await;
        for uri in ["/health", "/"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri} 应保持公开");
        }
    }

    #[tokio::test]
    async fn token_issuance_and_query_auth() {
        // AC-2：新建的 client 令牌可通过 ?token= 访问（mcp 端点用 query 携带）
        let app = test_router().await;
        let created = app
            .clone()
            .oneshot(
                req()
                    .method("POST")
                    .uri("/api/v1/admin/tokens")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"label":"probe","kind":"client"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::OK);
        let body = created.into_body().collect().await.unwrap().to_bytes();
        let doc: Value = serde_json::from_slice(&body).unwrap();
        let token = doc["token"].as_str().expect("plaintext token returned").to_string();
        assert!(token.starts_with(concat!("prism_", "client_")));

        // client 令牌不得进 admin 路由（admin 级要求）
        let as_client = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/admin/tokens?token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(as_client.status(), StatusCode::UNAUTHORIZED);

        // 但可用于 /api/v1/admin/session 探针
        let session = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/admin/session?token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(session.status(), StatusCode::OK);
        let body = session.into_body().collect().await.unwrap().to_bytes();
        let doc: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(doc["authenticated"], json!(true));
        assert_eq!(doc["kind"], json!("client"));
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = test_router().await;
        let response = app
            .oneshot(
                req()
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
            .oneshot(req().uri("/").body(Body::empty()).unwrap())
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
                req()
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
