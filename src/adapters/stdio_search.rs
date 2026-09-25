//! CHG-20260925 BUG-4: 搜索型 stdio MCP provider 的 unified_search 执行适配器。
//!
//! 根因是双层：配置层 search_types 未声明 + 执行层 stdio provider 根本没有
//! ProviderAdapter 实现（resolve_many 只在 HTTP adapter 里找）。本适配器把
//! `<id>__<search_tool>` 的 MCP 调用结果规范成 UnifiedResult 流，经
//! AdapterRegistry 注册后 search_ufn / unified_search 即可路由到 stdio 源。

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::{
    config::StdioProviderConfig,
    error::AppResult,
    models::{SearchType, UnifiedResult, UnifiedSearchRequest},
};

use super::{
    execute_with_timing, normalize_result, ProviderAdapter, ProviderResponse, StdioMcpRegistry,
};

/// 搜索型 stdio provider 适配器（ufn / bing-cn / open-websearch / ...）。
#[derive(Clone)]
pub struct StdioSearchAdapter {
    id: &'static str,
    rpm: f64,
    search_tool: String,
    search_types: Vec<SearchType>,
    registry: StdioMcpRegistry,
}

impl StdioSearchAdapter {
    pub fn new(config: &StdioProviderConfig, registry: StdioMcpRegistry) -> Self {
        // trait `id()` 返回 `&'static str`：动态 provider id 一次性泄漏
        //（声明 provider 数个位数，进程生命周期 = 泄漏生命周期，可接受）。
        let leaked: &'static str = Box::leak(config.id.clone().into_boxed_str());
        Self {
            id: leaked,
            rpm: config.rpm,
            search_tool: config
                .search_tool
                .clone()
                .unwrap_or_else(|| "web-search".to_string()),
            search_types: config.capabilities(),
            registry,
        }
    }
}

#[async_trait]
impl ProviderAdapter for StdioSearchAdapter {
    fn id(&self) -> &'static str {
        self.id
    }

    fn rpm(&self) -> f64 {
        self.rpm
    }

    fn supports(&self, search_type: &SearchType) -> bool {
        self.search_types.contains(search_type)
    }

    async fn execute(&self, request: &UnifiedSearchRequest) -> AppResult<ProviderResponse> {
        let provider_id = self.id;
        let full_name = format!("{}__{}", self.id, self.search_tool);
        let limit = request.options.limit.unwrap_or(10).min(50);
        let query = request.query.clone();
        let registry = self.registry.clone();
        execute_with_timing(provider_id, || async move {
            let raw = registry
                .call_tool(
                    &full_name,
                    json!({
                        "query": query,
                        "count": limit,
                        "format": "json",
                    }),
                )
                .await?;
            Ok(parse_stdio_results(provider_id, &raw, limit))
        })
        .await
    }
}

/// 健壮解析：MCP text content 里的 JSON（数组 / `{results:[...]}` / `{data:[...]}`），
/// 逐条按常见键名取 title/url/snippet；整体解析失败退化为单条 snippet——
/// 不因上游格式漂移让该 provider 整体失败（fan-out 语义见 service.rs）。
fn parse_stdio_results(provider_id: &str, raw: &Value, limit: usize) -> Vec<UnifiedResult> {
    let text = raw
        .get("content")
        .and_then(|content| content.get(0))
        .and_then(|item| item.get("text"))
        .and_then(|text| text.as_str())
        .unwrap_or_default();
    let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let items: Vec<Value> = match parsed {
        Value::Array(ref list) => list.clone(),
        Value::Object(ref object) => object
            .get("results")
            .or_else(|| object.get("data"))
            .or_else(|| object.get("items"))
            // ufn web-search 的 format=json 返回 Bing 风格 webPages（2026-09-25 实测）
            .or_else(|| object.get("webPages"))
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let results: Vec<UnifiedResult> = items
        .iter()
        .take(limit)
        .enumerate()
        .map(|(index, item)| {
            let title = item
                .get("title")
                .or_else(|| item.get("name"))
                .and_then(|value| value.as_str())
                .unwrap_or("(untitled)")
                .to_string();
            let url = item
                .get("url")
                .or_else(|| item.get("link"))
                .or_else(|| item.get("uri"))
                .and_then(|value| value.as_str())
                .map(|value| value.to_string());
            let snippet = item
                .get("snippet")
                .or_else(|| item.get("description"))
                .or_else(|| item.get("content"))
                .or_else(|| item.get("text"))
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string();
            normalize_result(
                provider_id,
                format!("{provider_id}-{index}"),
                title,
                url,
                snippet,
                1.0,
                Value::Null,
            )
        })
        .collect();
    if results.is_empty() && !text.trim().is_empty() {
        // 退化：把整段 text 当单条结果，保住信息量
        return vec![normalize_result(
            provider_id,
            format!("{provider_id}-0"),
            format!("{provider_id} result"),
            None,
            text.chars().take(2000).collect::<String>(),
            1.0,
            Value::Null,
        )];
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parses_json_array_content() {
        let raw = json!({
            "content": [{"type": "text", "text": r#"[{"title":"宁德时代","url":"https://qcc.com/x","snippet":"工商信息"},{"title":"第二条","url":"https://tianyancha.com/y","description":"desc"}]"#}]
        });
        let results = parse_stdio_results("ufn", &raw, 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "宁德时代");
        assert_eq!(results[0].url.as_deref(), Some("https://qcc.com/x"));
        assert_eq!(results[0].source, "ufn");
    }

    #[test]
    fn parses_results_wrapper_object() {
        let raw = json!({
            "content": [{"type": "text", "text": r#"{"results":[{"name":"wrapped","link":"https://a.b","content":"body text"}]}"#}]
        });
        let results = parse_stdio_results("ufn", &raw, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "wrapped");
        assert_eq!(results[0].url.as_deref(), Some("https://a.b"));
    }

    #[test]
    fn parses_bing_style_webpages_wrapper() {
        // ufn web-search 实测返回 {"webPages":[{name,url,snippet,...}]}
        let raw = json!({
            "content": [{"type": "text", "text": r#"{"webPages":[{"name":"宁德时代","url":"https://www.catl.com/about/","snippet":"企业简介"}]}"#}]
        });
        let results = parse_stdio_results("ufn", &raw, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "宁德时代");
        assert_eq!(results[0].url.as_deref(), Some("https://www.catl.com/about/"));
    }

    #[test]
    fn falls_back_to_snippet_on_unparseable_text() {
        let raw = json!({
            "content": [{"type": "text", "text": "纯文本回复没有 JSON 结构"}]
        });
        let results = parse_stdio_results("ufn", &raw, 10);
        assert_eq!(results.len(), 1);
        assert!(results[0].snippet.contains("纯文本回复"));
    }

    #[test]
    fn respects_limit() {
        let items: Vec<String> = (0..30).map(|i| format!(r#"{{"title":"t{i}"}}"#)).collect();
        let raw = json!({
            "content": [{"type": "text", "text": format!("[{}]", items.join(","))}]
        });
        let results = parse_stdio_results("ufn", &raw, 10);
        assert_eq!(results.len(), 10);
    }

    #[test]
    fn adapter_supports_follows_declared_types() {
        let config = StdioProviderConfig {
            id: "ufn".to_string(),
            title: "UniFuncs".to_string(),
            category: "business".to_string(),
            command: "node".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            enabled: true,
            search_capable: true,
            search_tool: Some("web-search".to_string()),
            search_types: vec!["web".to_string(), "finance".to_string()],
            rpm: 30.0,
        };
        let adapter = StdioSearchAdapter::new(&config, StdioMcpRegistry::empty());
        assert!(adapter.supports(&SearchType::Web));
        assert!(adapter.supports(&SearchType::Finance));
        assert!(!adapter.supports(&SearchType::Academic));
        assert_eq!(adapter.id(), "ufn");
        assert_eq!(adapter.rpm, 30.0);
    }
}
