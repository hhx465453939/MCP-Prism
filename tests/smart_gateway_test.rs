//! M1：单端点 smart gateway + TokenProfile + connect snippets 集成测试。
//!
//! 用 node 模拟 stdio MCP provider（pubmed / finance），经真实 Axum 路由走 `/mcp` JSON-RPC。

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
    config::StdioProviderConfig,
    network::NetworkConfig,
    server::{AppRuntime, build_router_from_parts},
    tokens::{ExposureMode, TokenKind, TokenProfile, TokenStore},
};
use serde_json::{Value, json};
use tower::ServiceExt;

fn mock_provider_script(provider: &str) -> String {
    format!(
        r#"
const readline = require('readline');
const rl = readline.createInterface({{input: process.stdin, crlfDelay: Infinity}});
const PROVIDER = {provider:?};
const TOOLS = PROVIDER === 'pubmed'
  ? [{{name: 'search', description: 'Search PubMed biomedical literature', inputSchema: {{type: 'object', properties: {{query: {{type: 'string'}}}}, required: ['query']}}}}]
  : [{{name: 'quote', description: 'Get stock quote', inputSchema: {{type: 'object', properties: {{symbol: {{type: 'string'}}}}, required: ['symbol']}}}}];
rl.on('line', (line) => {{
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.method === 'initialize') {{
    console.log(JSON.stringify({{jsonrpc: '2.0', id: req.id, result: {{protocolVersion: '2024-11-05', capabilities: {{tools: {{}}}}, serverInfo: {{name: PROVIDER, version: '1'}}}}}}));
  }} else if (req.method === 'notifications/initialized') {{
    // no response for notification
  }} else if (req.method === 'tools/list') {{
    console.log(JSON.stringify({{jsonrpc: '2.0', id: req.id, result: {{tools: TOOLS}}}}));
  }} else if (req.method === 'tools/call') {{
    console.log(JSON.stringify({{jsonrpc: '2.0', id: req.id, result: {{content: [{{type: 'text', text: 'provider=' + PROVIDER + ' tool=' + req.params.name + ' args=' + JSON.stringify(req.params.arguments || {{}})}}]}}}}));
  }}
}});
"#
    )
}

fn provider_config(id: &str) -> StdioProviderConfig {
    StdioProviderConfig {
        id: id.to_string(),
        title: format!("Mock {id}"),
        category: "test".to_string(),
        command: "node".to_string(),
        args: vec!["-e".to_string(), mock_provider_script(id)],
        env: HashMap::new(),
        cwd: None,
        enabled: true,
        search_capable: false,
        search_tool: None,
        search_types: vec![],
        rpm: 60.0,
    }
}

fn temp_token_path(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "prism-smart-{}-{}-{}",
        tag,
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("tokens.json")
}

/// 构造隔离路由并签发令牌；返回 (router, 各令牌明文)。
async fn setup(
    tag: &str,
    provider_ids: &[&str],
    token_profiles: Vec<TokenProfile>,
) -> (Router, Vec<(String, String)>) {
    let mut config = AppConfig::load().expect("load config");
    config.auth.require_client_key = false;
    config.providers.remote_mcp.clear();
    config.stdio_providers = provider_ids
        .iter()
        .map(|id| provider_config(id))
        .collect();
    let runtime = AppRuntime::from_config(config.clone()).expect("runtime");
    runtime.stdio.init(&config).await;
    let store = TokenStore::load(temp_token_path(tag)).expect("token store");
    let mut issued = Vec::new();
    for (index, profile) in token_profiles.into_iter().enumerate() {
        let (view, plaintext) = store
            .issue_with_profile(format!("test-{tag}-{index}"), TokenKind::Client, profile)
            .expect("issue token");
        issued.push((view.id, plaintext));
    }
    let app = build_router_from_parts(runtime, store, NetworkConfig::default());
    (app, issued)
}

async fn mcp_call(app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn tools_list(app: &Router, token: &str) -> Vec<String> {
    let (status, body) = mcp_call(
        app,
        token,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "tools/list should be 200, body={body}");
    body["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .collect()
}

fn smart(allowed: Option<Vec<&str>>, pinned: &[&str]) -> TokenProfile {
    TokenProfile {
        exposure_mode: ExposureMode::Smart,
        allowed_providers: allowed.map(|list| list.into_iter().map(ToOwned::to_owned).collect()),
        pinned_tools: pinned.iter().map(|item| item.to_string()).collect(),
        ..TokenProfile::default()
    }
}

fn assert_tool_fidelity(tools: &[Value], name: &str) -> Value {
    let tool = tools
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("tool {name} not found"))
        .clone();
    assert!(tool.get("description").and_then(Value::as_str).is_some());
    assert!(tool.get("inputSchema").is_some());
    tool
}

#[test]
fn test_legacy_tokens_json_deserializes_backwards_compatibly() {
    let path = temp_token_path("legacy");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    let legacy = json!({
        "version": 1,
        "tokens": [{
            "id": "tok_legacy",
            "label": "legacy-client",
            "kind": "client",
            "token": "legacy_plain_token_for_test",
            "created_at": "2026-01-01T00:00:00Z",
            "revoked": false
        }]
    });
    std::fs::write(&path, legacy.to_string()).expect("write legacy");
    let store = TokenStore::load(&path).expect("load legacy");
    let views = store.list().expect("list");
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].profile.exposure_mode, ExposureMode::Full);
    assert!(views[0].profile.allowed_providers.is_none());
    assert!(views[0].profile.pinned_tools.is_empty());
    assert_eq!(views[0].profile.max_direct_tools, 15);
    assert!(views[0].profile.rate_limit_rpm.is_none());
    let identity = store
        .verify("legacy_plain_token_for_test")
        .expect("verify")
        .expect("identity");
    assert_eq!(identity.profile.exposure_mode, ExposureMode::Full);
    assert!(identity.profile.allowed_providers.is_none());
}

#[tokio::test]
async fn test_smart_mode_exposes_only_4_meta_tools_plus_pinned() {
    let (app, tokens) = setup(
        "smart-pinned",
        &["pubmed"],
        vec![smart(None, &["pubmed__search"])],
    )
    .await;
    let token = &tokens[0].1;
    let names = tools_list(&app, token).await;
    assert_eq!(names.len(), 5, "expected 4 meta tools + 1 pinned, got {names:?}");
    for meta in [
        "prism_list_servers",
        "prism_search_tools",
        "prism_describe_tool",
        "prism_call_tool",
    ] {
        assert!(names.contains(&meta.to_string()), "missing meta tool {meta}");
    }
    assert!(names.contains(&"pubmed__search".to_string()));
    // 未置顶工具绝不出现（context 保持紧凑）。
    assert!(!names.contains(&"unified_search".to_string()));
}

#[tokio::test]
async fn test_smart_search_describe_call_respects_allowed_providers_acl() {
    let (app, tokens) = setup(
        "smart-acl",
        &["pubmed", "finance"],
        vec![smart(Some(vec!["finance"]), &["finance__quote"])],
    )
    .await;
    let token = &tokens[0].1;

    // 1) 搜索：finance-only token 搜 pubmed → 0 命中。
    let (status, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "prism_search_tools", "arguments": {"query": "pubmed"}}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let search = &body["result"]["structuredContent"];
    assert_eq!(search["tools"].as_array().map(Vec::len), Some(0), "pubmed leaks: {body}");
    assert_eq!(search["total"], 0);

    // server 过滤指定 pubmed 同样 0 命中（不泄露存在性）。
    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "prism_search_tools", "arguments": {"query": "search", "server": "pubmed"}}
        }),
    )
    .await;
    assert_eq!(body["result"]["structuredContent"]["total"], 0);

    // 2) describe：pubmed 工具被拒（-32003）；finance 工具保真返回 description/inputSchema。
    let (status, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "prism_describe_tool", "arguments": {"tool": "pubmed__search"}}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["error"]["code"], -32003, "body={body}");

    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "prism_describe_tool", "arguments": {"tool": "finance__quote"}}
        }),
    )
    .await;
    let described = &body["result"]["structuredContent"];
    // stdio 透传工具沿用既有 `[title] ` 前缀口径；原文内容必须完整保留。
    assert_eq!(described["description"], "[Mock finance] Get stock quote");
    assert_eq!(described["inputSchema"]["properties"]["symbol"]["type"], "string");

    // 3) prism_call_tool 调用 pubmed → permission denied (-32003)。
    let (status, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {"name": "prism_call_tool", "arguments": {"tool": "pubmed__search", "arguments": {"query": "x"}}}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["error"]["code"], -32003, "body={body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("permission denied"),
        "body={body}"
    );

    // 4) 调用允许的 finance 工具 → 原样执行并返回上游结果。
    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "prism_call_tool", "arguments": {"tool": "finance__quote", "arguments": {"symbol": "TEST"}}}
        }),
    )
    .await;
    let text = body["result"]["structuredContent"]["content"][0]["text"]
        .as_str()
        .unwrap_or("");
    assert!(
        text.contains("provider=finance") && text.contains("tool=quote") && text.contains("TEST"),
        "unexpected upstream result: {body}"
    );

    // 5) list_servers 只回允许的 provider。
    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": {"name": "prism_list_servers", "arguments": {}}
        }),
    )
    .await;
    let servers = body["result"]["structuredContent"]["servers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let ids: Vec<&str> = servers
        .iter()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["finance"], "servers leaked: {ids:?}");

    // 6) 搜索允许工具可命中。
    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {"name": "prism_search_tools", "arguments": {"query": "quote"}}
        }),
    )
    .await;
    let found: Vec<String> = body["result"]["structuredContent"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str).map(ToOwned::to_owned))
        .collect();
    assert!(found.contains(&"finance__quote".to_string()), "found={found:?}");
}

#[tokio::test]
async fn test_scoped_mode_exposes_only_selected_providers_directly() {
    let (app, tokens) = setup(
        "scoped",
        &["pubmed", "finance"],
        vec![TokenProfile {
            exposure_mode: ExposureMode::Scoped,
            allowed_providers: Some(vec!["finance".to_string()]),
            ..TokenProfile::default()
        }],
    )
    .await;
    let token = &tokens[0].1;
    let names = tools_list(&app, token).await;
    assert!(names.contains(&"finance__quote".to_string()), "names={names:?}");
    assert!(
        names.iter().all(|name| !name.contains("pubmed")),
        "scoped token leaked pubmed: {names:?}"
    );
    assert!(
        names.iter().all(|name| !name.starts_with("prism_")),
        "scoped mode should not expose meta tools: {names:?}"
    );
    assert!(
        names.iter().all(|name| name != "unified_search"),
        "aggregate builtin must be hidden under allowlist: {names:?}"
    );
    // 直接调用未授权工具（即使显式传名称）→ -32003。
    let (_, body) = mcp_call(
        &app,
        token,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "pubmed__search", "arguments": {"query": "x"}}
        }),
    )
    .await;
    assert_eq!(body["error"]["code"], -32003, "body={body}");
}

#[tokio::test]
async fn test_full_mode_with_allowlist_filters_and_legacy_passthrough() {
    let (app, tokens) = setup(
        "full",
        &["pubmed", "finance"],
        vec![
            TokenProfile {
                exposure_mode: ExposureMode::Full,
                allowed_providers: Some(vec!["pubmed".to_string()]),
                ..TokenProfile::default()
            },
            TokenProfile::default(),
        ],
    )
    .await;
    let restricted = tools_list(&app, &tokens[0].1).await;
    assert!(restricted.contains(&"pubmed__search".to_string()));
    assert!(restricted.iter().all(|name| !name.contains("finance")));

    let unrestricted = tools_list(&app, &tokens[1].1).await;
    assert!(unrestricted.contains(&"pubmed__search".to_string()));
    assert!(unrestricted.contains(&"finance__quote".to_string()));
    assert!(unrestricted.contains(&"unified_search".to_string()));

    // 还原工具定义保真断言（description/inputSchema 未被改写）。
    let (_, body) = mcp_call(
        &app,
        &tokens[1].1,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
    )
    .await;
    let tools = body["result"]["tools"].as_array().cloned().unwrap_or_default();
    let pubmed = assert_tool_fidelity(&tools, "pubmed__search");
    assert_eq!(pubmed["inputSchema"]["required"][0], "query");
    let finance = assert_tool_fidelity(&tools, "finance__quote");
    assert_eq!(finance["description"], "[Mock finance] Get stock quote");
}

#[tokio::test]
async fn test_connect_snippets_generate_valid_4_line_configs() {
    let payload = mcp_prism::cli_connect::build_connect_payload(
        "192.168.1.10",
        8787,
        "tok_SAMPLE_123456",
        Some("tok_sample"),
        "smart",
    );
    assert_eq!(payload["base_url"], "http://192.168.1.10:8787/mcp");
    assert_eq!(payload["mode"], "smart");
    let clients = payload["clients"].as_object().expect("clients map");
    for id in [
        "openclaw-mcporter",
        "openclaw-json",
        "claude-code",
        "cursor",
        "codex",
        "cherry-studio",
        "antigravity",
    ] {
        let entry = clients
            .get(id)
            .unwrap_or_else(|| panic!("missing client {id}"));
        let snippet = entry["snippet"].as_str().expect("snippet text");
        assert!(snippet.contains("192.168.1.10:8787/mcp"), "{id} missing url: {snippet}");
        assert!(snippet.contains("tok_SAMPLE_123456"), "{id} missing token: {snippet}");
        assert!(!entry["label"].as_str().unwrap_or("").is_empty());
        // JSON 客户端片段必须可解析。
        if id != "codex" {
            let parsed: Value = serde_json::from_str(snippet)
                .unwrap_or_else(|error| panic!("{id} snippet is not valid JSON: {error}\n{snippet}"));
            assert!(parsed.get("mcpServers").is_some() || parsed.get("mcp").is_some(), "{id}: {parsed}");
        }
    }
    let mcporter: Value =
        serde_json::from_str(clients["openclaw-mcporter"]["snippet"].as_str().unwrap()).unwrap();
    let url = mcporter["mcpServers"]["prism"]["url"].as_str().unwrap_or("");
    assert!(url.contains("http://192.168.1.10:8787/mcp") && url.contains("tok_SAMPLE_123456"));
    let codex = clients["codex"]["snippet"].as_str().unwrap();
    assert!(codex.contains("[mcp_servers.prism]"));
    assert!(codex.contains("url = \"http://192.168.1.10:8787/mcp\""));
    assert!(codex.contains("Authorization = \"Bearer tok_SAMPLE_123456\""));
    let antigravity: Value =
        serde_json::from_str(clients["antigravity"]["snippet"].as_str().unwrap()).unwrap();
    assert_eq!(
        antigravity["mcpServers"]["prism"]["serverUrl"],
        "http://192.168.1.10:8787/mcp"
    );
}
