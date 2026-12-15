//! 单端点智能网关（CHG-20261215-M1 / ADR-2）。
//!
//! `/mcp` 根据已认证令牌的 `TokenProfile` 呈现不同工具面：
//! - `smart`：仅 4 个紧凑元工具 + `pinned_tools` 置顶热工具（≤ `max_direct_tools`）；
//! - `scoped`：仅直接暴露 `allowed_providers` 选中的 provider 工具；
//! - `full`：沿用旧版全量工具面（`allowed_providers` 仍生效；未配置时与原行为完全一致）。
//!
//! 所有发现（list/search/describe）与执行（call）都经同一套
//! [`tool_allowed`] / `prism_call_tool` ACL，工具 `description` 与 `inputSchema` 100% 保真。

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::{
    auth::RevocationRegistry,
    error::{AppError, AppResult},
    models::ProviderCatalogEntry,
    server::{AppRuntime, process_tool_call},
    tokens::{ExposureMode, McpAccess, TokenProfile},
};

pub const META_LIST_SERVERS: &str = "prism_list_servers";
pub const META_SEARCH_TOOLS: &str = "prism_search_tools";
pub const META_DESCRIBE_TOOL: &str = "prism_describe_tool";
pub const META_CALL_TOOL: &str = "prism_call_tool";
pub const META_TOOL_NAMES: [&str; 4] = [
    META_LIST_SERVERS,
    META_SEARCH_TOOLS,
    META_DESCRIBE_TOOL,
    META_CALL_TOOL,
];

/// 4 个紧凑元工具定义（稳定 schema；不随 provider 变化）。
pub fn meta_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": META_LIST_SERVERS,
            "description": "List the MCP servers available to this token (id, title, category, transport, online, tool_count). Only servers permitted by this token's allowlist are returned.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": META_SEARCH_TOOLS,
            "description": "Search available MCP tools by keyword across servers allowed for this token. Returns compact tool names, server ids and short summaries. Use prism_describe_tool for the full verbatim schema, then prism_call_tool to invoke.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {"type": "string", "description": "Keywords describing the capability or tool name"},
                    "server": {"type": "string", "description": "Optional server/provider id filter"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 10}
                }
            }
        }),
        json!({
            "name": META_DESCRIBE_TOOL,
            "description": "Return the full verbatim description and inputSchema of a tool previously found via prism_search_tools.",
            "inputSchema": {
                "type": "object",
                "required": ["tool"],
                "properties": {
                    "tool": {"type": "string", "description": "Full tool name, e.g. server__tool"}
                }
            }
        }),
        json!({
            "name": META_CALL_TOOL,
            "description": "Invoke a tool by its full name (as returned by prism_search_tools) with a JSON arguments object. Enforces this token's server allowlist.",
            "inputSchema": {
                "type": "object",
                "required": ["tool"],
                "properties": {
                    "tool": {"type": "string", "description": "Full tool name, e.g. server__tool"},
                    "arguments": {"type": "object", "description": "Arguments passed verbatim to the tool"}
                }
            }
        }),
    ]
}

pub fn is_meta_tool(name: &str) -> bool {
    META_TOOL_NAMES.contains(&name)
}

/// 工具归属的 provider/server id：
/// - `{provider}__{tool}` → `{provider}`（stdio / remote 透传工具）
/// - `search_{provider}` → `{provider}`（内置搜索适配器）
/// - 其余内置管理工具 → `builtin`
pub fn tool_provider(name: &str) -> String {
    if let Some((provider, _)) = name.split_once("__") {
        return provider.to_string();
    }
    if let Some(rest) = name.strip_prefix("search_") {
        return rest.to_string();
    }
    "builtin".to_string()
}

/// 令牌是否可见/可调用该工具（严格 `allowed_providers` 隔离）。
///
/// - `allowed_providers = None`：不限制（旧行为）。
/// - `Some(list)`：仅允许 `{provider}__*` 与 `search_{provider}` 且 provider 在列表内；
///   内置聚合工具（`unified_search` 等）一律隐藏/拒绝，避免绕过白名单。
pub fn tool_allowed(name: &str, profile: &TokenProfile) -> bool {
    match &profile.allowed_providers {
        None => true,
        Some(list) => {
            if let Some((provider, _)) = name.split_once("__") {
                list.iter().any(|item| item == provider)
            } else if let Some(provider) = name.strip_prefix("search_") {
                list.iter().any(|item| item == provider)
            } else {
                false
            }
        }
    }
}

/// 过滤后的工具全集（所有暴露模式下都先过 ACL）。
pub fn allowed_tools(all_tools: &[Value], profile: &TokenProfile) -> Vec<Value> {
    all_tools
        .iter()
        .filter(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .map(|name| !is_meta_tool(name) && tool_allowed(name, profile))
                .unwrap_or(false)
        })
        .cloned()
        .collect()
}

/// 按 profile 生成 `/mcp` 的 `tools/list` 工具集。
pub fn list_tools(all_tools: &[Value], profile: &TokenProfile) -> Vec<Value> {
    match profile.exposure_mode {
        ExposureMode::Full => allowed_tools(all_tools, profile),
        ExposureMode::Scoped => scoped_tools(all_tools, profile),
        ExposureMode::Smart => smart_tools(all_tools, profile),
    }
}

fn scoped_tools(all_tools: &[Value], profile: &TokenProfile) -> Vec<Value> {
    match &profile.allowed_providers {
        Some(list) if !list.is_empty() => all_tools
            .iter()
            .filter(|tool| {
                tool.get("name")
                    .and_then(Value::as_str)
                    .map(|name| {
                        let provider = tool_provider(name);
                        list.iter().any(|item| item == &provider)
                    })
                    .unwrap_or(false)
            })
            .cloned()
            .collect(),
        _ => allowed_tools(all_tools, profile),
    }
}

fn smart_tools(all_tools: &[Value], profile: &TokenProfile) -> Vec<Value> {
    let mut out = meta_tool_definitions();
    let limit = profile.effective_max_direct_tools();
    let universe: HashMap<String, Value> = allowed_tools(all_tools, profile)
        .into_iter()
        .filter_map(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .map(|name| (name.to_string(), tool.clone()))
        })
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    for name in &profile.pinned_tools {
        if out.len() - META_TOOL_NAMES.len() >= limit {
            break;
        }
        if is_meta_tool(name) || !seen.insert(name.clone()) {
            continue;
        }
        if let Some(tool) = universe.get(name) {
            out.push(tool.clone());
        }
    }
    out
}

/// Smart 模式下的初始化提示（替代旧版 capability 说明）。
pub fn smart_instructions(profile: &TokenProfile) -> String {
    let pinned = if profile.pinned_tools.is_empty() {
        "no pinned hot tools".to_string()
    } else {
        format!("pinned hot tools: {}", profile.pinned_tools.join(", "))
    };
    format!(
        "This endpoint uses MCP Prism smart gateway (4 meta-tools + pinned hot tools; {pinned}). \
         Workflow: call `{META_LIST_SERVERS}` to see allowed servers, `{META_SEARCH_TOOLS}` to find a tool, \
         `{META_DESCRIBE_TOOL}` for its full schema, then `{META_CALL_TOOL}` to invoke it. \
         Pinned tools are directly callable by name."
    )
}

fn tool_field<'a>(tool: &'a Value, key: &str) -> Option<&'a Value> {
    tool.get(key)
}

fn tool_name(tool: &Value) -> Option<&str> {
    tool.get("name").and_then(Value::as_str)
}

/// 汇总所有 provider 的展示元数据（供 `prism_list_servers` 使用）。
pub async fn list_servers(
    runtime: &AppRuntime,
    profile: &TokenProfile,
) -> AppResult<Value> {
    let catalog: Vec<ProviderCatalogEntry> = runtime.service.provider_catalog();
    let stdio = runtime.stdio.list_status().await;
    let all_tools = crate::server::collect_all_tool_definitions(runtime).await;
    let mut tool_counts: HashMap<String, usize> = HashMap::new();
    for tool in &all_tools {
        if let Some(name) = tool_name(tool) {
            if is_meta_tool(name) {
                continue;
            }
            *tool_counts.entry(tool_provider(name)).or_insert(0) += 1;
        }
    }

    let mut rows: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let push = |row: Value, seen: &mut HashSet<String>, rows: &mut Vec<Value>| {
        let Some(id) = row.get("id").and_then(Value::as_str).map(ToOwned::to_owned) else {
            return;
        };
        if seen.insert(id) {
            rows.push(row);
        }
    };
    for entry in &stdio {
        if !profile.allows_provider(&entry.id) {
            continue;
        }
        push(
            json!({
                "id": entry.id,
                "title": entry.title,
                "category": entry.category,
                "transport": "stdio",
                "online": entry.online,
                "tool_count": entry.tool_count,
            }),
            &mut seen,
            &mut rows,
        );
    }
    for remote in &runtime.config.providers.remote_mcp {
        if !profile.allows_provider(&remote.id) {
            continue;
        }
        let count = tool_counts.get(&remote.id).copied().unwrap_or(0);
        push(
            json!({
                "id": remote.id,
                "title": remote.title.clone().unwrap_or_else(|| remote.id.clone()),
                "category": "remote",
                "transport": "remote",
                "online": count > 0,
                "tool_count": count,
            }),
            &mut seen,
            &mut rows,
        );
    }
    for entry in &catalog {
        if !profile.allows_provider(&entry.id) {
            continue;
        }
        let count = tool_counts.get(&entry.id).copied().unwrap_or(0);
        push(
            json!({
                "id": entry.id,
                "title": entry.title,
                "category": entry.category,
                "transport": "builtin",
                "online": entry.available,
                "tool_count": count,
            }),
            &mut seen,
            &mut rows,
        );
    }
    // builtin 聚合工具（仅当不受 allowlist 限制时可见）。
    if profile.allowed_providers.is_none() {
        let builtin_count = tool_counts.get("builtin").copied().unwrap_or(0);
        push(
            json!({
                "id": "builtin",
                "title": "Prism Built-in",
                "category": "builtin",
                "transport": "builtin",
                "online": true,
                "tool_count": builtin_count,
            }),
            &mut seen,
            &mut rows,
        );
    }
    rows.sort_by(|left, right| {
        left.get("id")
            .and_then(Value::as_str)
            .cmp(&right.get("id").and_then(Value::as_str))
    });
    let total = rows.len();
    Ok(json!({
        "servers": rows,
        "total": total,
        "allowed_providers": profile.allowed_providers,
    }))
}

fn tokenize(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn summarize(description: &str) -> String {
    let trimmed = description.trim();
    if trimmed.chars().count() <= 160 {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(157).collect();
    out.push_str("...");
    out
}

/// 轻量加权关键词检索（BM25 风格简化版：name/server/description 加权 + 词频饱和）。
fn score_tool(tool: &Value, query: &str, query_tokens: &[String]) -> f64 {
    let name = tool_name(tool).unwrap_or("").to_ascii_lowercase();
    let description = tool
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let server = tool_provider(tool_name(tool).unwrap_or("")).to_ascii_lowercase();
    if query_tokens.is_empty() {
        return 0.5;
    }
    let mut score = 0.0;
    if name == query {
        score += 12.0;
    }
    if name.contains(query) {
        score += 5.0;
    }
    for token in query_tokens {
        let name_hits = name.matches(token.as_str()).count() as f64;
        let desc_hits = description.matches(token.as_str()).count() as f64;
        let server_hit = server.contains(token.as_str());
        if name_hits > 0.0 {
            score += 4.0 + (1.0 + name_hits).ln();
        }
        if server_hit {
            score += 3.0;
        }
        if desc_hits > 0.0 {
            // 词频饱和：同一词在长描述里刷屏不无限加分。
            score += 1.5 * (desc_hits / (1.0 + desc_hits));
        }
    }
    score
}

/// `prism_search_tools`：在令牌允许的工具全集上做关键词检索。
pub async fn search_tools(
    runtime: &AppRuntime,
    profile: &TokenProfile,
    arguments: &Value,
) -> AppResult<Value> {
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if query.is_empty() {
        return Err(AppError::Validation("query is required".to_string()));
    }
    let server_filter = arguments
        .get("server")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(10)
        .clamp(1, 50);

    // server 显式指定但不在 allowlist → 空结果（不泄露其工具是否存在）。
    if let Some(server) = server_filter
        && !profile.allows_provider(server)
    {
        return Ok(json!({
            "query": query,
            "server": server,
            "tools": [],
            "total": 0,
        }));
    }

    let all_tools = crate::server::collect_all_tool_definitions(runtime).await;
    let universe: Vec<Value> = allowed_tools(&all_tools, profile)
        .into_iter()
        .filter(|tool| match server_filter {
            Some(server) => tool_name(tool).map(tool_provider).as_deref() == Some(server),
            None => true,
        })
        .collect();
    let lower_query = query.to_ascii_lowercase();
    let query_tokens = tokenize(query);

    let mut scored: Vec<(f64, Value)> = Vec::new();
    for tool in universe {
        let score = score_tool(&tool, &lower_query, &query_tokens);
        if score <= 0.0 {
            continue;
        }
        let name = tool_name(&tool).unwrap_or("").to_string();
        let server = tool_provider(&name);
        let description = tool
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        scored.push((
            score,
            json!({
                "name": name,
                "server": server,
                "summary": summarize(description),
            }),
        ));
    }
    scored.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.1
                    .get("name")
                    .and_then(Value::as_str)
                    .cmp(&right.1.get("name").and_then(Value::as_str))
            })
    });
    let total = scored.len();
    let tools: Vec<Value> = scored.into_iter().take(limit).map(|(_, item)| item).collect();
    Ok(json!({
        "query": query,
        "server": server_filter,
        "tools": tools,
        "total": total,
    }))
}

/// `prism_describe_tool`：返回原样 `description` 与 `inputSchema`。
pub async fn describe_tool(
    runtime: &AppRuntime,
    profile: &TokenProfile,
    arguments: &Value,
) -> AppResult<Value> {
    let tool = arguments
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::Validation("tool is required".to_string()))?;
    let all_tools = crate::server::collect_all_tool_definitions(runtime).await;
    let allowed = tool_allowed(tool, profile);
    if let Some(definition) = all_tools.iter().find(|item| tool_name(item) == Some(tool)) {
        if !allowed {
            return Err(AppError::Auth(format!(
                "tool `{tool}` is not allowed by this token profile"
            )));
        }
        return Ok(json!({
            "name": tool,
            "server": tool_provider(tool),
            "description": tool_field(definition, "description").cloned().unwrap_or(Value::Null),
            "inputSchema": tool_field(definition, "inputSchema").cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
        }));
    }
    Err(AppError::Validation(format!("unknown tool: {tool}")))
}

/// `prism_call_tool`：ACL 校验后原样转发到统一工具调用分发。
pub async fn call_tool(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    access: &McpAccess,
    arguments: &Value,
) -> AppResult<Value> {
    let tool = arguments
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::Validation("tool is required".to_string()))?;
    if is_meta_tool(tool) {
        return Err(AppError::Validation(format!(
            "cannot invoke meta-tool `{tool}` via {META_CALL_TOOL}"
        )));
    }
    let tool_args = arguments
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !tool_allowed(tool, &access.profile) {
        return Err(AppError::Auth(format!(
            "tool `{tool}` is not allowed by this token profile"
        )));
    }
    let all_tools = crate::server::collect_all_tool_definitions(runtime).await;
    if !all_tools.iter().any(|item| tool_name(item) == Some(tool)) {
        return Err(AppError::Validation(format!("unknown tool: {tool}")));
    }
    process_tool_call(runtime, revocations, tool, tool_args, &access.profile).await
}

/// 执行 4 个元工具之一。
pub async fn execute_meta(
    runtime: &AppRuntime,
    revocations: &RevocationRegistry,
    access: &McpAccess,
    name: &str,
    arguments: Value,
) -> AppResult<Value> {
    match name {
        META_LIST_SERVERS => list_servers(runtime, &access.profile).await,
        META_SEARCH_TOOLS => search_tools(runtime, &access.profile, &arguments).await,
        META_DESCRIBE_TOOL => describe_tool(runtime, &access.profile, &arguments).await,
        META_CALL_TOOL => call_tool(runtime, revocations, access, &arguments).await,
        other => Err(AppError::Validation(format!("unknown meta tool: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, description: &str) -> Value {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": {}}
        })
    }

    fn sample_tools() -> Vec<Value> {
        vec![
            tool("pubmed__search", "Search PubMed biomedical literature"),
            tool("pubmed__fetch", "Fetch a PubMed abstract"),
            tool("finance__quote", "Get a stock quote"),
            tool("finance__financials", "Company financial statements"),
            tool("unified_search", "Aggregate search over providers"),
            tool("search_finance", "Search finance provider directly"),
            tool("search_pubmed", "Search pubmed provider directly"),
        ]
    }

    #[test]
    fn tool_provider_attribution() {
        assert_eq!(tool_provider("pubmed__search"), "pubmed");
        assert_eq!(tool_provider("search_finance"), "finance");
        assert_eq!(tool_provider("unified_search"), "builtin");
    }

    #[test]
    fn tool_allowed_enforces_provider_acl() {
        let profile = TokenProfile {
            allowed_providers: Some(vec!["finance".to_string()]),
            ..TokenProfile::default()
        };
        assert!(tool_allowed("finance__quote", &profile));
        assert!(tool_allowed("search_finance", &profile));
        assert!(!tool_allowed("pubmed__search", &profile));
        assert!(!tool_allowed("unified_search", &profile));
        let unrestricted = TokenProfile::default();
        assert!(tool_allowed("unified_search", &unrestricted));
        assert!(tool_allowed("pubmed__search", &unrestricted));
    }

    #[test]
    fn smart_list_only_meta_and_pinned() {
        let tools = sample_tools();
        let profile = TokenProfile {
            exposure_mode: ExposureMode::Smart,
            allowed_providers: None,
            pinned_tools: vec!["pubmed__search".to_string(), "finance__quote".to_string()],
            ..TokenProfile::default()
        };
        let listed = list_tools(&tools, &profile);
        let names: Vec<&str> = listed.iter().filter_map(|item| item.get("name")).filter_map(Value::as_str).collect();
        assert_eq!(names.len(), 6);
        for meta in META_TOOL_NAMES {
            assert!(names.contains(&meta));
        }
        assert!(names.contains(&"pubmed__search"));
        assert!(names.contains(&"finance__quote"));
        assert!(!names.contains(&"unified_search"));
    }

    #[test]
    fn smart_pinned_respects_acl_and_limit() {
        let tools = sample_tools();
        let profile = TokenProfile {
            exposure_mode: ExposureMode::Smart,
            allowed_providers: Some(vec!["finance".to_string()]),
            pinned_tools: vec![
                "pubmed__search".to_string(),
                "finance__quote".to_string(),
                "finance__financials".to_string(),
            ],
            max_direct_tools: 1,
            ..TokenProfile::default()
        };
        let listed = list_tools(&tools, &profile);
        let names: Vec<&str> = listed.iter().filter_map(|item| item.get("name")).filter_map(Value::as_str).collect();
        assert_eq!(names.len(), 5, "4 meta + 1 pinned max");
        assert!(names.contains(&"finance__quote"));
        assert!(!names.contains(&"pubmed__search"));
        assert!(!names.contains(&"finance__financials"));
    }

    #[test]
    fn scoped_list_exposes_selected_providers_only() {
        let tools = sample_tools();
        let profile = TokenProfile {
            exposure_mode: ExposureMode::Scoped,
            allowed_providers: Some(vec!["finance".to_string()]),
            ..TokenProfile::default()
        };
        let listed = list_tools(&tools, &profile);
        let names: Vec<&str> = listed.iter().filter_map(|item| item.get("name")).filter_map(Value::as_str).collect();
        assert!(!names.is_empty());
        assert!(names.contains(&"finance__quote"));
        assert!(names.contains(&"search_finance"));
        assert!(!names.contains(&"pubmed__search"));
        assert!(!names.contains(&"search_pubmed"));
        assert!(!names.contains(&"unified_search"));
    }

    #[test]
    fn full_mode_without_allowlist_is_legacy_passthrough() {
        let tools = sample_tools();
        let listed = list_tools(&tools, &TokenProfile::default());
        assert_eq!(listed.len(), tools.len());
    }

    #[test]
    fn search_ranking_prefers_name_and_respects_acl() {
        let tools = sample_tools();
        let profile = TokenProfile {
            allowed_providers: Some(vec!["finance".to_string()]),
            ..TokenProfile::default()
        };
        // 令牌只允许 finance：即使 query=pubmed 也不得命中任何 pubmed 工具。
        let universe = allowed_tools(&tools, &profile);
        let query_tokens = tokenize("pubmed");
        let hits = universe
            .iter()
            .filter(|tool| score_tool(tool, "pubmed", &query_tokens) > 0.0)
            .count();
        assert_eq!(hits, 0, "pubmed must not leak to a finance-only token");
        // finance query 命中 finance 工具且 name 匹配得分高于描述匹配。
        let query_tokens = tokenize("quote");
        let quote = universe
            .iter()
            .find(|tool| tool_name(tool) == Some("finance__quote"))
            .expect("quote tool");
        let financials = universe
            .iter()
            .find(|tool| tool_name(tool) == Some("finance__financials"))
            .expect("financials tool");
        assert!(score_tool(quote, "quote", &query_tokens) > score_tool(financials, "quote", &query_tokens));
    }

    #[test]
    fn summarize_truncates_long_descriptions() {
        let long = "x".repeat(400);
        let summary = summarize(&long);
        assert!(summary.chars().count() <= 160);
        assert!(summary.ends_with("..."));
    }
}
