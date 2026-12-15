//! M0：远程 MCP 传输错误回退边界 + streamable-http `Mcp-Session-Id` 会话续传测试。
//!
//! 全部使用本机 `127.0.0.1` 临时 mock HTTP 服务，无外网依赖。

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use mcp_prism::adapters::RemoteMcpAdapter;
use mcp_prism::config::{ProxyConfig, ProxyMode, RemoteMcpServerConfig};
use mcp_prism::http_client::ProxyAwareHttpClient;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct Recorded {
    headers: HashMap<String, String>,
    body: Value,
}

type Responder =
    Arc<dyn Fn(&Recorded) -> (u16, Vec<(&'static str, String)>, String) + Send + Sync + 'static>;

struct MockServer {
    url: String,
    records: Arc<Mutex<Vec<Recorded>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockServer {
    fn requests(&self) -> Vec<Recorded> {
        self.records.lock().expect("records lock").clone()
    }

    fn request_count(&self) -> usize {
        self.records.lock().expect("records lock").len()
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn start_mock(responder: Responder) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock listener");
    let addr = listener.local_addr().expect("local addr");
    let records: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
    let records_task = records.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let responder = responder.clone();
            let records = records_task.clone();
            tokio::spawn(async move {
                let mut buf: Vec<u8> = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end: Option<usize> = None;
                let mut content_length = 0usize;
                loop {
                    let read = match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => read,
                    };
                    buf.extend_from_slice(&chunk[..read]);
                    if header_end.is_none()
                        && let Some(pos) = find_header_end(&buf)
                    {
                        header_end = Some(pos);
                        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                        for line in head.lines().skip(1) {
                            if let Some((name, value)) = line.split_once(':')
                                && name.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_length = value.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(pos) = header_end
                        && buf.len() >= pos + 4 + content_length
                    {
                        break;
                    }
                }
                let Some(pos) = header_end else {
                    return;
                };
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                let mut headers = HashMap::new();
                for line in head.lines().skip(1) {
                    if let Some((name, value)) = line.split_once(':') {
                        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
                    }
                }
                let body_bytes = &buf[(pos + 4).min(buf.len())..];
                let body = serde_json::from_slice::<Value>(
                    &body_bytes[..body_bytes.len().min(content_length.max(body_bytes.len()))],
                )
                .unwrap_or(Value::Null);
                let recorded = Recorded { headers, body };
                records.lock().expect("records lock").push(recorded.clone());
                let (status, extra_headers, response_body) = responder(&recorded);
                let reason = match status {
                    200 => "OK",
                    202 => "Accepted",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    404 => "Not Found",
                    502 => "Bad Gateway",
                    503 => "Service Unavailable",
                    _ => "Status",
                };
                let mut response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    response_body.len()
                );
                for (name, value) in extra_headers {
                    response.push_str(&format!("{name}: {value}\r\n"));
                }
                response.push_str("\r\n");
                response.push_str(&response_body);
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.flush().await;
            });
        }
    });
    MockServer {
        url: format!("http://{addr}/mcp"),
        records,
        task,
    }
}

fn server_config(id: &str, url: &str, fallback_url: Option<&str>) -> RemoteMcpServerConfig {
    RemoteMcpServerConfig {
        id: id.to_string(),
        title: Some(id.to_string()),
        url: url.to_string(),
        fallback_url: fallback_url.map(ToOwned::to_owned),
        danger_accept_invalid_certs: false,
        headers: BTreeMap::new(),
        search_types: Vec::new(),
        search_tool: None,
        query_arg: None,
        limit_arg: None,
        rpm: 60.0,
    }
}

fn adapter(config: RemoteMcpServerConfig) -> RemoteMcpAdapter {
    let proxy = ProxyConfig {
        mode: ProxyMode::Direct,
        http_proxy: None,
        https_proxy: None,
        all_proxy: None,
        no_proxy: Vec::new(),
    };
    let client = ProxyAwareHttpClient::new(5_000, &proxy).expect("http client");
    RemoteMcpAdapter::new(config, client)
}

fn ok_result(marker: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {"content": [{"type": "text", "text": marker}]}
    })
    .to_string()
}

#[tokio::test]
async fn test_jsonrpc_app_error_does_not_trigger_fallback_url() {
    let primary = start_mock(Arc::new(|_req| {
        (
            200,
            vec![],
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "error": {"code": -32001, "message": "access denied (deny_profile)"}
            })
            .to_string(),
        )
    }))
    .await;
    let fallback = start_mock(Arc::new(|_req| (200, vec![], ok_result("fallback-ok")))).await;

    let adapter = adapter(server_config(
        "acl_demo",
        &primary.url,
        Some(&fallback.url),
    ));
    let error = adapter
        .call_raw("demo_tool", json!({}))
        .await
        .expect_err("JSON-RPC app error must be returned as error");
    let message = error.to_string();
    assert!(
        message.contains("access denied"),
        "error must preserve upstream message, got: {message}"
    );
    assert!(
        message.contains("JSON-RPC error"),
        "error should be classified as JSON-RPC error, got: {message}"
    );
    assert_eq!(primary.request_count(), 1, "primary called once");
    assert_eq!(
        fallback.request_count(),
        0,
        "fallback_url must NOT be called on JSON-RPC/ACL errors"
    );
}

#[tokio::test]
async fn test_http_4xx_app_error_does_not_trigger_fallback_url() {
    let primary = start_mock(Arc::new(|_req| {
        (
            404,
            vec![],
            json!({"error": {"code": -32001, "message": "profile not found"}}).to_string(),
        )
    }))
    .await;
    let fallback = start_mock(Arc::new(|_req| (200, vec![], ok_result("fallback-ok")))).await;

    let adapter = adapter(server_config(
        "fourxx_demo",
        &primary.url,
        Some(&fallback.url),
    ));
    let error = adapter
        .call_raw("demo_tool", json!({}))
        .await
        .expect_err("HTTP 4xx must not trigger fallback");
    assert!(error.to_string().contains("http 404"));
    assert_eq!(fallback.request_count(), 0, "4xx must not fall back");
}

#[tokio::test]
async fn test_transport_or_5xx_error_triggers_fallback_url() {
    // 子场景 A：主上游 HTTP 502 → 回退成功。
    let primary_502 = start_mock(Arc::new(|_req| {
        (
            502,
            vec![],
            json!({"error": {"code": -32000, "message": "bad gateway"}}).to_string(),
        )
    }))
    .await;
    let fallback = start_mock(Arc::new(|_req| (200, vec![], ok_result("fallback-ok")))).await;
    let adapter_502 = adapter(server_config(
        "fivexx_demo",
        &primary_502.url,
        Some(&fallback.url),
    ));
    let result = adapter_502
        .call_raw("demo_tool", json!({}))
        .await
        .expect("5xx should fall back and succeed");
    assert_eq!(result["content"][0]["text"], "fallback-ok");
    assert_eq!(primary_502.request_count(), 1);
    assert_eq!(fallback.request_count(), 1, "fallback receives exactly one request");

    // 子场景 B：主上游连接拒绝（拿一个刚释放的本地端口）→ 回退成功。
    let probe = TcpListener::bind("127.0.0.1:0").await.expect("bind probe");
    let closed_port = probe.local_addr().expect("probe addr").port();
    drop(probe);
    let fallback_refused = start_mock(Arc::new(|_req| (200, vec![], ok_result("fallback-refused-ok")))).await;
    let adapter_refused = adapter(server_config(
        "refused_demo",
        &format!("http://127.0.0.1:{closed_port}/mcp"),
        Some(&fallback_refused.url),
    ));
    let result = adapter_refused
        .call_raw("demo_tool", json!({}))
        .await
        .expect("connection refused should fall back and succeed");
    assert_eq!(result["content"][0]["text"], "fallback-refused-ok");
    assert_eq!(fallback_refused.request_count(), 1);
}

#[tokio::test]
async fn test_streamable_http_session_id_header_persisted() {
    let session_id = "sess-test-123";
    let mock = start_mock(Arc::new(move |req| {
        let method = req
            .body
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("");
        let header = req
            .headers
            .get("mcp-session-id")
            .cloned()
            .unwrap_or_default();
        match method {
            "initialize" => (
                200,
                vec![("Mcp-Session-Id", session_id.to_string())],
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "serverInfo": {"name": "mock", "version": "1"}
                    }
                })
                .to_string(),
            ),
            "notifications/initialized" => (202, vec![], String::new()),
            "tools/list" => {
                if header != session_id {
                    (
                        400,
                        vec![],
                        json!({
                            "jsonrpc": "2.0",
                            "error": {"code": -32001, "message": "missing mcp-session-id"}
                        })
                        .to_string(),
                    )
                } else {
                    (
                        200,
                        vec![],
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {"tools": [{
                                "name": "echo",
                                "description": "echo text",
                                "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}
                            }]}
                        })
                        .to_string(),
                    )
                }
            }
            "tools/call" => {
                if header != session_id {
                    (
                        400,
                        vec![],
                        json!({
                            "jsonrpc": "2.0",
                            "error": {"code": -32001, "message": "missing mcp-session-id"}
                        })
                        .to_string(),
                    )
                } else {
                    (
                        200,
                        vec![],
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {"content": [{"type": "text", "text": "echo:hi"}]}
                        })
                        .to_string(),
                    )
                }
            }
            _ => (
                404,
                vec![],
                json!({"error": {"message": "unknown method"}}).to_string(),
            ),
        }
    }))
    .await;
    let adapter = adapter(server_config("session_demo", &mock.url, None));

    let tools = adapter.list_tools().await.expect("tools/list after session init");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "echo");

    let result = adapter
        .call_raw("echo", json!({"text": "hi"}))
        .await
        .expect("tools/call with session header");
    assert_eq!(result["content"][0]["text"], "echo:hi");

    let requests = mock.requests();
    let methods: Vec<&str> = requests
        .iter()
        .filter_map(|req| req.body.get("method").and_then(Value::as_str))
        .collect();
    assert!(
        methods.contains(&"initialize"),
        "adapter must initialize to obtain session id: {methods:?}"
    );
    assert!(
        methods.contains(&"notifications/initialized"),
        "adapter must send notifications/initialized: {methods:?}"
    );
    // 第一次 tools/list 无会话头 → 服务端要求会话 → 重试带 Mcp-Session-Id。
    let list_calls: Vec<&Recorded> = requests
        .iter()
        .filter(|req| req.body.get("method").and_then(Value::as_str) == Some("tools/list"))
        .collect();
    assert!(list_calls.len() >= 2, "expected retry after session init");
    assert_eq!(
        list_calls.last().expect("list").headers.get("mcp-session-id").map(String::as_str),
        Some(session_id),
        "retried tools/list must carry Mcp-Session-Id"
    );
    let call = requests
        .iter()
        .find(|req| req.body.get("method").and_then(Value::as_str) == Some("tools/call"))
        .expect("tools/call recorded");
    assert_eq!(
        call.headers.get("mcp-session-id").map(String::as_str),
        Some(session_id),
        "tools/call must carry the persisted Mcp-Session-Id"
    );
}
