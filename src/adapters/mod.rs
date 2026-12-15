mod amap;
mod brave;
mod census;
mod datagov;
mod finance_mcp;
mod github_graphql;
mod github_rest;
mod metaso;
mod openalex;
mod openfda;
mod pubmed;
mod remote_mcp;
pub mod stdio;
mod stdio_search;
mod tavily;
mod zhipu;

use std::{collections::HashMap, sync::Arc, time::Instant};

use async_trait::async_trait;
use chrono::Utc;
use secrecy::ExposeSecret;
use serde_json::json;

use crate::{
    config::{AppConfig, ProviderConfig, StdioProviderConfig},
    error::{AppError, AppResult},
    http_client::ProxyAwareHttpClient,
    models::{ProviderCatalogEntry, SearchType, UnifiedResult, UnifiedSearchRequest},
};

pub use amap::AmapAdapter;
pub use brave::BraveAdapter;
pub use census::CensusAdapter;
pub use datagov::DataGovAdapter;
pub use finance_mcp::FinanceMcpAdapter;
pub use github_graphql::GitHubGraphqlAdapter;
pub use github_rest::GitHubRestAdapter;
pub use metaso::MetasoAdapter;
pub use openalex::OpenAlexAdapter;
pub use openfda::OpenFdaAdapter;
pub use pubmed::PubMedAdapter;
pub use remote_mcp::RemoteMcpAdapter;
pub use stdio::StdioMcpRegistry;
pub use stdio_search::StdioSearchAdapter;
pub use tavily::TavilyAdapter;
pub use zhipu::ZhipuAdapter;

/// 透传工具命名空间分隔符：`{provider_id}__{original_tool}`（stdio 与 remote 同一口径）。
const REMOTE_TOOL_NS_SEP: &str = "__";

#[derive(Debug, Clone)]
pub struct ProviderResponse {
    pub provider_id: String,
    pub results: Vec<UnifiedResult>,
    pub latency_ms: u64,
}

#[async_trait]
pub trait ProviderAdapter: Send + Sync {
    fn id(&self) -> &str;
    fn rpm(&self) -> f64;
    fn supports(&self, search_type: &SearchType) -> bool;
    async fn execute(&self, request: &UnifiedSearchRequest) -> AppResult<ProviderResponse>;
}

#[derive(Clone)]
pub struct AdapterRegistry {
    adapters: Vec<Arc<dyn ProviderAdapter>>,
    remote_adapters: Vec<Arc<RemoteMcpAdapter>>,
    /// CHG-20261124: 远程 MCP 透传工具索引（`{id}__{tool}` 命名空间化，描述/schema 原样保留）。
    /// `from_config` 阶段为空，由 `init_remote_tools()` 启动期异步填充。
    remote_tools: Arc<tokio::sync::RwLock<Vec<serde_json::Value>>>,
    catalog: Vec<ProviderCatalogEntry>,
}

impl AdapterRegistry {
    /// CHG-20260925 BUG-4: 接收 StdioMcpRegistry（Arc 共享，init 后 client 可见），
    /// 为 search_capable 且声明了 search_types 的 stdio provider 注册搜索适配器。
    pub fn from_config(config: &AppConfig, stdio: &StdioMcpRegistry) -> AppResult<Self> {
        let client = ProxyAwareHttpClient::new(config.server.request_timeout_ms, &config.proxy)?;
        let mut adapters: Vec<Arc<dyn ProviderAdapter>> = Vec::new();
        let mut remote_adapters: Vec<Arc<RemoteMcpAdapter>> = Vec::new();

        for server in &config.providers.remote_mcp {
            let adapter = Arc::new(RemoteMcpAdapter::new(server.clone(), client.clone()));
            remote_adapters.push(adapter.clone());
            adapters.push(adapter);
        }

        push_if_available(
            &mut adapters,
            &config.providers.brave,
            BraveAdapter::new(config.providers.brave.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.tavily,
            TavilyAdapter::new(config.providers.tavily.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.zhipu,
            ZhipuAdapter::new(config.providers.zhipu.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.metaso,
            MetasoAdapter::new(config.providers.metaso.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.pubmed,
            PubMedAdapter::new(config.providers.pubmed.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.openalex,
            OpenAlexAdapter::new(config.providers.openalex.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.amap,
            AmapAdapter::new(config.providers.amap.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.finance_mcp,
            FinanceMcpAdapter::new(config.providers.finance_mcp.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.github_rest,
            GitHubRestAdapter::new(config.providers.github_rest.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.github_graphql,
            GitHubGraphqlAdapter::new(config.providers.github_graphql.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.datagov,
            DataGovAdapter::new(config.providers.datagov.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.openfda,
            OpenFdaAdapter::new(config.providers.openfda.clone(), client.clone()),
        );
        push_if_available(
            &mut adapters,
            &config.providers.census,
            CensusAdapter::new(config.providers.census.clone(), client),
        );

        // 搜索型 stdio MCP provider 接入 unified_search 执行层（双层根因之执行层）。
        // 配置 search_capable=true + search_types 非空才注册（声明式，不做空=兜底）。
        for stdio_config in StdioProviderConfig::load_all() {
            if stdio_config.search_capable && !stdio_config.search_types.is_empty() {
                adapters.push(Arc::new(StdioSearchAdapter::new(&stdio_config, stdio.clone())));
            }
        }

        Ok(Self {
            adapters,
            remote_adapters,
            remote_tools: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            catalog: config.provider_catalog(),
        })
    }

    pub fn available_provider_ids(&self) -> Vec<String> {
        self.catalog
            .iter()
            .filter(|provider| provider.available)
            .map(|provider| provider.id.clone())
            .collect()
    }

    pub fn resolve_many(
        &self,
        ids: &[String],
        search_type: &SearchType,
    ) -> Vec<Arc<dyn ProviderAdapter>> {
        let mut resolved = Vec::new();
        for id in ids {
            if let Some(adapter) = self
                .adapters
                .iter()
                .find(|adapter| adapter.id() == id && adapter.supports(search_type))
            {
                resolved.push(adapter.clone());
            }
        }
        resolved
    }

    pub fn catalog(&self) -> Vec<ProviderCatalogEntry> {
        self.catalog.clone()
    }

    /// All provider ids (including dynamically configured adapters) that
    /// support the given search type.
    pub fn provider_ids_supporting(&self, search_type: &SearchType) -> Vec<String> {
        self.adapters
            .iter()
            .filter(|adapter| adapter.supports(search_type))
            .map(|adapter| adapter.id().to_string())
            .collect()
    }

    /// Pass through an arbitrary tool call to a configured remote MCP server.
    /// Returns the raw MCP `result` payload. Fails with Validation if the
    /// server id is unknown.
    pub async fn remote_mcp_call(
        &self,
        server_id: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> AppResult<serde_json::Value> {
        let adapter = self
            .remote_adapters
            .iter()
            .find(|adapter| adapter.id() == server_id)
            .ok_or_else(|| {
                AppError::Validation(format!(
                    "unknown remote MCP server '{server_id}'; configured: {}",
                    self.remote_adapters
                        .iter()
                        .map(|adapter| adapter.id().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
        adapter.call_raw(tool, arguments).await
    }

    /// CHG-20261124: 启动期索引远程 MCP 透传工具。
    ///
    /// 逐个远程端点 `tools/list` → 登记为 `{server_id}__{original_tool}`，
    /// `description` 改写为 `[title] 原描述`（与 stdio 透传口径一致），`inputSchema` 原样保留。
    /// 单个端点失败只 warn，不影响其余端点与启动。
    pub async fn init_remote_tools(&self) {
        // 并发拉取：远程端点可达性不一，串行会让启动时间叠加（每个端点一次 RTT）。
        let results = futures::future::join_all(
            self.remote_adapters
                .iter()
                .map(|adapter| async move { (adapter.clone(), adapter.list_tools().await) }),
        )
        .await;

        let mut registered: Vec<serde_json::Value> = Vec::new();
        for (adapter, outcome) in results {
            let tools = match outcome {
                Ok(tools) => tools,
                Err(error) => {
                    tracing::warn!(
                        id = adapter.id(),
                        "remote MCP tools/list failed (tools hidden for this server): {error}"
                    );
                    continue;
                }
            };
            let title = adapter.title().to_string();
            let mut count = 0usize;
            for tool in tools {
                let name = match tool.get("name").and_then(|value| value.as_str()) {
                    Some(name) if !name.is_empty() => name.to_string(),
                    _ => continue,
                };
                let mut definition = tool.clone();
                definition["name"] = json!(format!(
                    "{}{}{}",
                    adapter.id(),
                    REMOTE_TOOL_NS_SEP,
                    name
                ));
                let description = definition
                    .get("description")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string();
                definition["description"] = json!(format!("[{title}] {description}"));
                if definition.get("inputSchema").is_none() {
                    definition["inputSchema"] = json!({"type": "object", "properties": {}});
                }
                registered.push(definition);
                count += 1;
            }
            tracing::info!(id = adapter.id(), tools = count, "remote MCP tools indexed");
        }
        *self.remote_tools.write().await = registered;
    }

    /// 全部远程 MCP 透传工具定义，供 `/mcp` 的 `tools/list` 合并。
    pub async fn remote_tool_definitions(&self) -> Vec<serde_json::Value> {
        self.remote_tools.read().await.clone()
    }

    /// 该命名空间化工具名是否为已登记的远程 MCP 透传工具。
    pub async fn has_remote_tool(&self, full_name: &str) -> bool {
        self.remote_tools
            .read()
            .await
            .iter()
            .any(|tool| tool.get("name").and_then(|value| value.as_str()) == Some(full_name))
    }

    /// 远程 MCP 工具透传：`{server_id}__{tool}` → 对应端点 `tools/call`。
    pub async fn call_remote_tool(
        &self,
        full_name: &str,
        arguments: serde_json::Value,
    ) -> AppResult<serde_json::Value> {
        let (server_id, tool) = full_name.split_once(REMOTE_TOOL_NS_SEP).ok_or_else(|| {
            AppError::Validation(format!("invalid remote MCP tool name: {full_name}"))
        })?;
        self.remote_mcp_call(server_id, tool, arguments).await
    }
}

fn push_if_available<T>(
    items: &mut Vec<Arc<dyn ProviderAdapter>>,
    config: &ProviderConfig,
    adapter: T,
) where
    T: ProviderAdapter + 'static,
{
    if config.is_available() {
        items.push(Arc::new(adapter));
    }
}

pub fn normalize_result(
    provider_id: &str,
    id: impl Into<String>,
    title: impl Into<String>,
    url: Option<String>,
    snippet: impl Into<String>,
    score: f64,
    metadata: serde_json::Value,
) -> UnifiedResult {
    UnifiedResult {
        id: id.into(),
        title: title.into(),
        url,
        snippet: snippet.into(),
        score,
        source: provider_id.to_string(),
        metadata,
        timestamp: Utc::now(),
    }
}

pub async fn execute_with_timing<F, Fut>(
    provider_id: &str,
    func: F,
) -> AppResult<ProviderResponse>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = AppResult<Vec<UnifiedResult>>>,
{
    let started = Instant::now();
    let results = func().await?;
    Ok(ProviderResponse {
        provider_id: provider_id.to_string(),
        results,
        latency_ms: started.elapsed().as_millis() as u64,
    })
}

pub fn extract_results_list(
    payload: &serde_json::Value,
) -> Vec<HashMap<String, serde_json::Value>> {
    payload
        .get("results")
        .and_then(|value| value.as_array())
        .or_else(|| payload.get("data").and_then(|value| value.as_array()))
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| item.as_object().cloned())
        .map(|item| item.into_iter().collect::<HashMap<_, _>>())
        .collect()
}

pub fn fallback_text(item: &HashMap<String, serde_json::Value>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| item.get(*key).and_then(|value| value.as_str()))
        .unwrap_or_default()
        .to_string()
}

pub fn fallback_url(item: &HashMap<String, serde_json::Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| item.get(*key).and_then(|value| value.as_str()))
        .map(ToOwned::to_owned)
}

pub fn metadata_object(extra: &[(&str, serde_json::Value)]) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    for (key, value) in extra {
        object.insert((*key).to_string(), value.clone());
    }
    json!(object)
}

fn missing_api_key(config: &ProviderConfig) -> AppError {
    AppError::Provider(format!("provider {} is missing api key", config.id))
}

pub(crate) fn require_api_key(config: &ProviderConfig) -> AppResult<String> {
    config
        .api_key
        .as_ref()
        .map(|value| value.expose_secret().to_string())
        .ok_or_else(|| missing_api_key(config))
}
