//! M2：管理 REST API v2 + Next.js 静态嵌入适配（ADR-3 / ADR-4）。

use std::collections::HashMap;
use std::path::PathBuf;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use mcp_prism::{
    AppConfig,
    config::{RemoteMcpServerConfig, StdioProviderConfig},
    embedded,
    network::NetworkConfig,
    server::{AppRuntime, build_router_from_parts},
    tokens::{TokenKind, TokenStore},
};
use serde_json::{Value, json};
use tower::ServiceExt;

fn temp_path(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "prism-admin-{tag}-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join("tokens.json")
}

async fn setup(tag: &str) -> (Router, String) {
    let mut config = AppConfig::load().expect("config");
    config.auth.require_client_key = false;
    config.providers.remote_mcp = vec![RemoteMcpServerConfig {
        id: "remote_demo".to_string(),
        title: Some("Remote Demo".to_string()),
        url: "http://127.0.0.1:9/mcp".to_string(),
        fallback_url: None,
        danger_accept_invalid_certs: false,
        headers: Default::default(),
        search_types: vec![],
        search_tool: None,
        query_arg: None,
        limit_arg: None,
        rpm: 60.0,
    }];
    config.stdio_providers = vec![StdioProviderConfig {
        id: "stdio_demo".to_string(),
        title: "Stdio Demo".to_string(),
        category: "test".to_string(),
        command: "node".to_string(),
        args: vec!["-e".to_string(), "setInterval(()=>{},1000)".to_string()],
        env: HashMap::new(),
        cwd: None,
        enabled: true,
        search_capable: false,
        search_tool: None,
        search_types: vec![],
        rpm: 60.0,
    }];
    let runtime = AppRuntime::from_config(config).expect("runtime");
    let store = TokenStore::load(temp_path(tag)).expect("token store");
    let (_view, admin_token) = store
        .issue("admin-test".to_string(), TokenKind::Admin)
        .expect("issue admin");
    let app = build_router_from_parts(runtime, store, NetworkConfig::default());
    (app, admin_token)
}

async fn request(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .expect("build request"),
        None => builder.body(Body::empty()).expect("build request"),
    };
    let response = app.clone().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn json_body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn test_admin_servers_unified_list_and_probe() {
    let (app, admin) = setup("servers").await;
    let (status, _, bytes) = request(&app, "GET", "/api/v1/admin/servers", Some(&admin), None).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    let servers = body["servers"].as_array().expect("servers array");
    let kinds: Vec<&str> = servers
        .iter()
        .filter_map(|row| row.get("kind").and_then(Value::as_str))
        .collect();
    assert!(kinds.contains(&"stdio"), "kinds={kinds:?}");
    assert!(kinds.contains(&"remote"), "kinds={kinds:?}");
    assert!(kinds.contains(&"builtin"), "kinds={kinds:?}");
    let stdio = servers
        .iter()
        .find(|row| row["id"] == "stdio_demo")
        .expect("stdio row");
    assert_eq!(stdio["online"], false);
    assert!(stdio["error_summary"].as_str().is_some());
    assert!(stdio.get("tool_count").is_some());
    assert!(stdio.get("latency_ms").is_some());
    assert_eq!(stdio["transport"], "stdio");
    let remote = servers
        .iter()
        .find(|row| row["id"] == "remote_demo")
        .expect("remote row");
    assert_eq!(remote["transport"], "remote");
    assert!(remote.get("url").is_some());
    // 既有 mcp-servers 端点继续可用。
    let (status, _, _) = request(&app, "GET", "/api/v1/admin/mcp-servers", Some(&admin), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn test_admin_token_profile_crud_and_connect_snippets() {
    let (app, admin) = setup("tokens").await;
    let (status, _, bytes) = request(
        &app,
        "POST",
        "/api/v1/admin/tokens",
        Some(&admin),
        Some(json!({
            "label": "smart-client",
            "kind": "client",
            "exposure_mode": "smart",
            "allowed_providers": ["finance"],
            "pinned_tools": ["finance__quote"],
            "max_direct_tools": 8,
            "rate_limit_rpm": 60
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create token failed: {}", String::from_utf8_lossy(&bytes));
    let created = json_body(&bytes);
    let token_id = created["id"].as_str().expect("token id").to_string();
    let plaintext = created["token"].as_str().expect("plaintext").to_string();
    assert_eq!(created["profile"]["exposure_mode"], "smart");
    assert_eq!(created["profile"]["max_direct_tools"], 8);

    // PATCH：切 scoped、清空 allowlist（null）、改 pinned/上限/限流。
    let (status, _, bytes) = request(
        &app,
        "PATCH",
        &format!("/api/v1/admin/tokens/{token_id}"),
        Some(&admin),
        Some(json!({
            "exposure_mode": "scoped",
            "allowed_providers": null,
            "pinned_tools": [],
            "max_direct_tools": 5,
            "rate_limit_rpm": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch failed: {}", String::from_utf8_lossy(&bytes));
    let patched = json_body(&bytes);
    assert_eq!(patched["ok"], true);
    assert_eq!(patched["token"]["profile"]["exposure_mode"], "scoped");
    assert!(patched["token"]["profile"]["allowed_providers"].is_null());
    assert_eq!(patched["token"]["profile"]["max_direct_tools"], 5);
    assert!(patched["token"]["profile"]["rate_limit_rpm"].is_null());

    // 列表：掩码且带 profile。
    let (status, _, bytes) = request(&app, "GET", "/api/v1/admin/tokens", Some(&admin), None).await;
    assert_eq!(status, StatusCode::OK);
    let tokens_body = String::from_utf8_lossy(&bytes).to_string();
    assert!(!tokens_body.contains(&plaintext), "token list must not leak plaintext");
    let listed = json_body(&bytes);
    let client = listed["tokens"]
        .as_array()
        .expect("tokens")
        .iter()
        .find(|row| row["id"] == token_id.as_str())
        .expect("client token");
    assert_eq!(client["profile"]["exposure_mode"], "scoped");
    assert_eq!(client["kind"], "client");

    // Connect snippets：含指定 token 明文、7 客户端、正确 host。
    let (status, _, bytes) = request(
        &app,
        "GET",
        &format!("/api/v1/admin/connect-snippets?token_id={token_id}&host=192.168.1.10"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "snippets failed: {}", String::from_utf8_lossy(&bytes));
    let snippets = json_body(&bytes);
    assert_eq!(snippets["base_url"], "http://192.168.1.10:8787/mcp");
    let clients = snippets["clients"].as_object().expect("clients");
    assert_eq!(clients.len(), 7);
    for id in [
        "openclaw-mcporter",
        "openclaw-json",
        "claude-code",
        "cursor",
        "codex",
        "cherry-studio",
        "antigravity",
    ] {
        let snippet = clients[id]["snippet"].as_str().expect("snippet");
        assert!(snippet.contains("http://192.168.1.10:8787/mcp"), "{id}: {snippet}");
        assert!(snippet.contains(&plaintext), "{id} missing token");
    }
    // 不存在的 token_id → 400。
    let (status, _, _) = request(
        &app,
        "GET",
        "/api/v1/admin/connect-snippets?token_id=tok_missing",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // 普通 client 令牌不能访问 admin 端点。
    let (status, _, _) = request(
        &app,
        "GET",
        "/api/v1/admin/connect-snippets",
        Some(&plaintext),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_admin_env_status_never_returns_plaintext_secrets() {
    let (app, admin) = setup("env").await;
    let dir = std::env::temp_dir().join(format!(
        "prism-env-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(&dir).expect("dir");
    let env_file = dir.join(".env");
    let secret_value = "super-secret-value-9876";
    std::fs::write(
        &env_file,
        format!("MCP_PRISM_TEST_SECRET_KEY={secret_value}\nMCP_PRISM_PORT=8787\n"),
    )
    .expect("write env file");
    // SAFETY: 仅此测试读取该环境变量，测试结束即清理。
    unsafe {
        std::env::set_var("MCP_PRISM_ENV_FILE", &env_file);
    }
    let (status, _, bytes) = request(&app, "GET", "/api/v1/admin/env-status", Some(&admin), None).await;
    unsafe {
        std::env::remove_var("MCP_PRISM_ENV_FILE");
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(status, StatusCode::OK);
    let body_text = String::from_utf8_lossy(&bytes).to_string();
    assert!(
        !body_text.contains(secret_value),
        "env-status leaked plaintext secret: {body_text}"
    );
    let body = json_body(&bytes);
    let keys = body["keys"].as_array().expect("keys array");
    let row = keys
        .iter()
        .find(|item| item["key"] == "MCP_PRISM_TEST_SECRET_KEY")
        .expect("test key row");
    assert_eq!(row["configured"], true);
    assert_eq!(row["masked_preview"], "…9876");
    assert!(row.get("value").is_none(), "must not include raw value field");
    // 未配置项：configured=false，masked_preview=null。
    if let Some(unset) = keys.iter().find(|item| item["key"] == "MCP_PRISM_NEVER_SET_KEY") {
        assert_eq!(unset["configured"], false);
        assert!(unset["masked_preview"].is_null());
    }
}

#[tokio::test]
async fn test_admin_tools_try_executes_with_timeout_and_records_call() {
    let (app, admin) = setup("try").await;
    let (status, _, bytes) = request(
        &app,
        "POST",
        "/api/v1/admin/tools/try",
        Some(&admin),
        Some(json!({"tool": "provider_catalog", "arguments": {}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "try failed: {}", String::from_utf8_lossy(&bytes));
    let body = json_body(&bytes);
    assert_eq!(body["ok"], true, "body={body}");
    assert!(body["duration_ms"].is_u64());
    assert!(body["result"]["providers"].is_array());
    assert!(body["error"].is_null());

    // 未知工具：ok=false + error，不 5xx。
    let (status, _, bytes) = request(
        &app,
        "POST",
        "/api/v1/admin/tools/try",
        Some(&admin),
        Some(json!({"tool": "definitely__missing", "arguments": {}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["ok"], false);
    assert!(!body["error"].as_str().unwrap_or("").is_empty());

    // 调用记录中出现 tools/try。
    let (status, _, bytes) = request(&app, "GET", "/api/v1/admin/calls?limit=20", Some(&admin), None).await;
    assert_eq!(status, StatusCode::OK);
    let calls = json_body(&bytes);
    let rows = calls["calls"].as_array().expect("calls");
    assert!(
        rows.iter().any(|row| row["method"] == "tools/try" && row["target"] == "provider_catalog"),
        "calls={calls}"
    );
}

#[tokio::test]
async fn test_embedded_nextjs_routes_and_next_assets_served() {
    let (app, _admin) = setup("embedded").await;
    for route in ["/", "/servers", "/keys", "/activity", "/settings"] {
        let (status, headers, bytes) = request(&app, "GET", route, None, None).await;
        assert_eq!(status, StatusCode::OK, "route {route} should be 200");
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.starts_with("text/html"),
            "route {route} content-type={content_type}"
        );
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("<html") || text.contains("<!doctype"), "route {route}: {text}");
        assert!(
            !text.to_ascii_uppercase().contains("0F1B26"),
            "legacy navy color must not appear on {route}"
        );
    }
    // Next.js 静态导出资源（真实构建后必须存在）：MIME + immutable cache。
    if let Some(asset) = embedded::first_asset_with_prefix("_next/static/") {
        let (status, headers, bytes) =
            request(&app, "GET", &format!("/{asset}"), None, None).await;
        assert_eq!(status, StatusCode::OK, "asset /{asset} should be 200");
        assert!(!bytes.is_empty());
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let cache = headers
            .get("cache-control")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        assert_eq!(cache, "public, max-age=31536000, immutable");
        if asset.ends_with(".js") {
            assert!(content_type.starts_with("application/javascript"), "{content_type}");
        } else if asset.ends_with(".css") {
            assert!(content_type.starts_with("text/css"), "{content_type}");
        } else if asset.ends_with(".woff2") {
            assert_eq!(content_type, "font/woff2");
        } else if asset.ends_with(".svg") {
            assert_eq!(content_type, "image/svg+xml");
        }
        // 缺失的 _next 资源必须 404，绝不回退 index.html 假 200。
        let (status, _, _) = request(
            &app,
            "GET",
            "/_next/static/definitely-missing-asset.js",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    } else {
        // 前端尚未构建时仅为占位页，记录明确提示（M3 构建后此分支不再走）。
        eprintln!("NOTE: frontend/out has no _next/static assets yet; rebuild after frontend build to verify real assets");
    }
}
