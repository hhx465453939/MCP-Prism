use std::{
    collections::{BTreeMap, HashMap},
    env, fmt, str::FromStr,
};

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

use crate::{
    error::{AppError, AppResult},
    models::{DispatchStrategy, ProviderCatalogEntry, SearchType},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RemoteMcpServerConfig {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub url: String,
    /// CHG-20261215-M3：主上游不可达（连接失败/超时/非 2xx）时自动回退的备用 URL（可选）。
    #[serde(default)]
    pub fallback_url: Option<String>,
    /// CHG-20261215-M3：仅主上游启用（内网 EasyTier 直连使用自签/主机名证书，IP 访问需跳过校验）。
    #[serde(default)]
    pub danger_accept_invalid_certs: bool,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub search_types: Vec<SearchType>,
    #[serde(default)]
    pub search_tool: Option<String>,
    #[serde(default)]
    pub query_arg: Option<String>,
    #[serde(default)]
    pub limit_arg: Option<String>,
    #[serde(default = "default_remote_rpm")]
    pub rpm: f64,
}

fn default_remote_rpm() -> f64 {
    60.0
}

/// 远程 MCP 配置文件的默认路径（[`CHG-20261204`](tasks/CHG-20261204-prism-token-gateway) M9）。
///
/// 迁移前它们被硬挤在 `.env` 的 `MCP_PRISM_REMOTE_MCP_SERVERS_B64`（base64 黑盒）里，
/// Web 端无法编辑、运维无法直接看、改一个 URL 要重新 base64 编码。
/// 现在改为明文 JSON（`0600`，`config/prism/` 已 gitignore），`.env` 里的旧值
/// **保留不删**，作为一键回滚底。
pub fn remote_providers_path() -> String {
    env_first(&["MCP_PRISM_REMOTE_PROVIDERS_FILE"])
        .unwrap_or_else(|| "config/prism/remote_providers.json".to_string())
}

/// 读取远程 MCP：优先明文 JSON 文件；文件不存在但 `.env` 有值 → 自动导出并落盘。
pub fn parse_remote_mcp_servers() -> Vec<RemoteMcpServerConfig> {
    let path = remote_providers_path();

    // 1) 文件优先
    if let Ok(content) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<RemoteMcpServerConfig>>(&content)
    {
        return list
            .into_iter()
            .filter(|server| !server.url.trim().is_empty())
            .collect();
    }

    // 2) 回落 `.env`（旧机制），成功后尽量导出一份明文文件
    let servers = parse_remote_mcp_servers_from_env();
    if !servers.is_empty() {
        match write_remote_providers(&path, &servers) {
            Ok(()) => tracing::info!(
                path = %path,
                count = servers.len(),
                "remote MCP providers exported to plaintext json (one-time migration)"
            ),
            Err(error) => tracing::warn!(
                path = %path,
                "failed to export remote MCP providers: {error} (env fallback still active)"
            ),
        }
    }
    servers
}

/// 从 `.env` 解析远程 MCP（旧机制，保留为导出源与回滚底）。
fn parse_remote_mcp_servers_from_env() -> Vec<RemoteMcpServerConfig> {
    let raw = env_first(&["MCP_PRISM_REMOTE_MCP_SERVERS"]).unwrap_or_default();
    let raw = if raw.trim().is_empty() {
        env_first(&["MCP_PRISM_REMOTE_MCP_SERVERS_B64"])
            .and_then(|encoded| {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded.trim())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
            })
            .unwrap_or_default()
    } else {
        raw
    };
    if raw.trim().is_empty() {
        return Vec::new();
    }
    match serde_json::from_str::<Vec<RemoteMcpServerConfig>>(&raw) {
        Ok(servers) => servers
            .into_iter()
            .filter(|server| !server.url.trim().is_empty())
            .collect(),
        Err(error) => {
            eprintln!("[config] MCP_PRISM_REMOTE_MCP_SERVERS parse failed: {error}");
            Vec::new()
        }
    }
}

/// 把远程 MCP 写成明文 JSON（`0600`，temp + rename 原子替换）。
///
/// 返回的路径已落盘；失败只 warn 不阻断启动（`.env` 回滚底仍有效）。
pub fn write_remote_providers(
    path: &str,
    servers: &[RemoteMcpServerConfig],
) -> AppResult<()> {
    use std::{io::Write, path::Path};

    let target = Path::new(path);
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| AppError::Config(format!("create {}: {err}", parent.display())))?;
    }
    let body = serde_json::to_string_pretty(servers)?;
    let temp = target.with_extension("json.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|err| AppError::Config(format!("open {}: {err}", temp.display())))?;
        file.write_all(body.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|err| AppError::Config(format!("write {}: {err}", temp.display())))?;
    }
    std::fs::rename(&temp, target)
        .map_err(|err| AppError::Config(format!("rename to {}: {err}", target.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub auth: AuthConfig,
    pub router: RouterConfig,
    pub proxy: ProxyConfig,
    pub cache: CacheConfig,
    pub rate_limit: RateLimitConfig,
    pub observability: ObservabilityConfig,
    pub providers: ProviderConfigs,
    /// 配置驱动的 stdio 型 MCP provider（从 stdio_providers.json 加载，无需重编译即可增删）
    pub stdio_providers: Vec<StdioProviderConfig>,
    pub log_format: LogFormat,
}

impl AppConfig {
    pub fn load() -> AppResult<Self> {
        // CHG-20261204 M9：必须用 `*_override` 变体。
        //
        // `dotenvy::from_filename` 的行为是「**不覆盖**进程已有环境变量」，于是：
        //   ① systemd 单元里已经设过的键（如 `MCP_PRISM_REQUEST_TIMEOUT_MS`）永远以单元为准；
        //   ② 进程内 `config/reload` 时，改过的 `.env` 完全读不到新值（热重载形同虚设）。
        // 改为 override 后，`.env` 是唯一可信源，改完 reload 即生效。
        // 注：`.env` 里只放 `MCP_PRISM_*` 与上游 API Key，不涉及 PATH 等进程关键变量，覆盖安全。
        let _ = dotenvy::from_filename_override(".env");
        let _ = dotenvy::from_filename_override(".env.local");

        Ok(Self {
            server: ServerConfig::from_env(),
            auth: AuthConfig::from_env(),
            router: RouterConfig::from_env(),
            proxy: ProxyConfig::from_env(),
            cache: CacheConfig::from_env(),
            rate_limit: RateLimitConfig::from_env(),
            observability: ObservabilityConfig::from_env(),
            providers: ProviderConfigs::from_env(),
            stdio_providers: StdioProviderConfig::load_all(),
            log_format: LogFormat::from_env(),
        })
    }

    pub fn provider_catalog(&self) -> Vec<ProviderCatalogEntry> {
        let mut catalog = self.providers.catalog();
        // CHG-20261124: 只收录「真能参与统一搜索」的 stdio provider。
        //
        // 原因（实测缺陷）：catalog 驱动 `search_<id>` 工具生成（mcp.rs）。若把
        // 所有 stdio provider 都并进来，会产生两类问题：
        // 1) stdio id 与原生 provider id 同名的（如 pubmed/brave）→ catalog 出现两条同 id
        //    → `search_pubmed` 等工具**重名**，严格 MCP 客户端会去重或报错；
        // 2) 未注册搜索适配器（search_capable=false）的 stdio provider 也会生成
        //    `search_<id>`，但调用必失败（无 adapter 支持）→ 对模型是假工具。
        //
        // stdio 的可视化仍走 `/api/v1/admin/stdio`、`/health.stdio` 与 `tools/list` 的
        // `{id}__{tool}` 透传工具，不依赖 catalog。
        catalog.extend(
            self.stdio_providers
                .iter()
                .filter(|provider| {
                    provider.is_available()
                        && provider.search_capable
                        && !provider.search_types.is_empty()
                })
                .map(StdioProviderConfig::catalog_entry),
        );
        catalog
    }

    pub fn routing_mode_label(&self) -> String {
        if self.router.enable_llm {
            "dual-line".to_string()
        } else {
            "heuristic-only".to_string()
        }
    }

    pub fn redacted_snapshot(&self) -> ConfigSnapshot {
        ConfigSnapshot {
            host: self.server.host.clone(),
            port: self.server.port,
            admin_port: self.server.admin_port,
            require_client_key: self.auth.require_client_key,
            routing_mode: self.routing_mode_label(),
            proxy_mode: self.proxy.mode.to_string(),
            redis_enabled: self.cache.redis_url.is_some(),
            metrics_enabled: self.observability.metrics_enabled,
            providers: self.provider_catalog(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ConfigSnapshot {
    pub host: String,
    pub port: u16,
    pub admin_port: u16,
    pub require_client_key: bool,
    pub routing_mode: String,
    pub proxy_mode: String,
    pub redis_enabled: bool,
    pub metrics_enabled: bool,
    pub providers: Vec<ProviderCatalogEntry>,
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    /// 管理面板端口（同进程双地址绑定；0 = 关闭面板监听）
    pub admin_port: u16,
    pub request_timeout_ms: u64,
    pub sse_keepalive_seconds: u64,
}

impl ServerConfig {
    fn from_env() -> Self {
        Self {
            host: env_first(&["MCP_PRISM_HOST"]).unwrap_or_else(|| "127.0.0.1".to_string()),
            port: env_parse(&["MCP_PRISM_PORT"]).unwrap_or(8787),
            admin_port: env_parse(&["MCP_PRISM_ADMIN_PORT"]).unwrap_or(10_950),
            request_timeout_ms: env_parse(&["MCP_PRISM_REQUEST_TIMEOUT_MS"]).unwrap_or(12_000),
            sse_keepalive_seconds: env_parse(&["MCP_PRISM_SSE_KEEPALIVE_SECONDS"]).unwrap_or(15),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub hmac_secret: SecretString,
    pub encryption_key: SecretString,
    pub require_client_key: bool,
    pub trust_stdio_transport: bool,
    /// 静态令牌库文件（CHG-20261204）。默认 `config/prism/tokens.json`（0600，gitignore）。
    pub tokens_file: String,
}

impl AuthConfig {
    fn from_env() -> Self {
        Self {
            hmac_secret: secret_from_aliases(&["MCP_PRISM_HMAC_SECRET"]).unwrap_or_else(|| {
                SecretString::new("local-dev-hmac-secret".to_string().into_boxed_str())
            }),
            encryption_key: secret_from_aliases(&["MCP_PRISM_ENCRYPTION_KEY"]).unwrap_or_else(
                || SecretString::new("local-dev-encryption-key".to_string().into_boxed_str()),
            ),
            require_client_key: env_bool(&["MCP_PRISM_REQUIRE_CLIENT_KEY"]).unwrap_or(false),
            trust_stdio_transport: env_bool(&["MCP_PRISM_TRUST_STDIO_TRANSPORT"]).unwrap_or(true),
            tokens_file: env_first(&["MCP_PRISM_TOKENS_FILE"])
                .unwrap_or_else(|| "config/prism/tokens.json".to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyMode {
    System,
    Direct,
    Custom,
}

impl fmt::Display for ProxyMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => write!(f, "system"),
            Self::Direct => write!(f, "direct"),
            Self::Custom => write!(f, "custom"),
        }
    }
}

impl FromStr for ProxyMode {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" => Ok(Self::System),
            "direct" => Ok(Self::Direct),
            "custom" => Ok(Self::Custom),
            other => Err(AppError::Config(format!("unknown proxy mode: {other}"))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub no_proxy: Vec<String>,
}

impl ProxyConfig {
    fn from_env() -> Self {
        let http_proxy = env_first(&["MCP_PRISM_HTTP_PROXY", "HTTP_PROXY", "http_proxy"]);
        let https_proxy = env_first(&["MCP_PRISM_HTTPS_PROXY", "HTTPS_PROXY", "https_proxy"]);
        let all_proxy = env_first(&["MCP_PRISM_ALL_PROXY", "ALL_PROXY", "all_proxy"]);
        let mode = env_first(&["MCP_PRISM_PROXY_MODE"])
            .and_then(|raw| ProxyMode::from_str(&raw).ok())
            .unwrap_or_else(|| {
                if http_proxy.is_some() || https_proxy.is_some() || all_proxy.is_some() {
                    ProxyMode::Custom
                } else {
                    ProxyMode::System
                }
            });

        Self {
            mode,
            http_proxy,
            https_proxy,
            all_proxy,
            no_proxy: env_first(&["MCP_PRISM_NO_PROXY", "NO_PROXY", "no_proxy"])
                .map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RouterConfig {
    pub enable_llm: bool,
    pub base_url: Option<String>,
    pub endpoint: String,
    pub model: Option<String>,
    pub api_key: Option<SecretString>,
    pub experiments: Vec<RoutingExperiment>,
}

impl RouterConfig {
    fn from_env() -> Self {
        Self {
            enable_llm: env_bool(&["MCP_PRISM_ROUTER_ENABLE_LLM"]).unwrap_or(false),
            base_url: env_first(&["MCP_PRISM_ROUTER_BASE_URL"]),
            endpoint: env_first(&["MCP_PRISM_ROUTER_ENDPOINT"])
                .unwrap_or_else(|| "/chat/completions".to_string()),
            model: env_first(&["MCP_PRISM_ROUTER_MODEL"]),
            api_key: secret_from_aliases(&["MCP_PRISM_ROUTER_API_KEY"]),
            experiments: env_first(&["MCP_PRISM_ROUTER_EXPERIMENTS"])
                .and_then(|raw| serde_json::from_str::<Vec<RoutingExperiment>>(&raw).ok())
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RoutingExperiment {
    pub name: String,
    #[serde(default)]
    pub search_types: Vec<SearchType>,
    pub variants: Vec<RoutingVariant>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RoutingVariant {
    pub name: String,
    pub weight: u16,
    #[serde(default)]
    pub primary_sources: Vec<String>,
    #[serde(default)]
    pub secondary_sources: Vec<String>,
    #[serde(default = "default_dispatch_strategy")]
    pub strategy: DispatchStrategy,
}

fn default_dispatch_strategy() -> DispatchStrategy {
    DispatchStrategy::Parallel
}

#[derive(Debug, Clone)]
pub struct CacheConfig {
    pub ttl_seconds: u64,
    pub redis_url: Option<String>,
    pub key_prefix: String,
    pub realtime_ttl_seconds: u64,
    pub daily_ttl_seconds: u64,
    pub monthly_ttl_seconds: u64,
    pub yearly_ttl_seconds: u64,
}

impl CacheConfig {
    fn from_env() -> Self {
        Self {
            ttl_seconds: env_parse(&["MCP_PRISM_CACHE_TTL_SECONDS"]).unwrap_or(60),
            redis_url: env_first(&["REDIS_URL", "MCP_PRISM_REDIS_URL"]),
            key_prefix: env_first(&["MCP_PRISM_CACHE_PREFIX"])
                .unwrap_or_else(|| "mcp-prism".to_string()),
            realtime_ttl_seconds: env_parse(&["MCP_PRISM_CACHE_TTL_REALTIME_SECONDS"])
                .unwrap_or(300),
            daily_ttl_seconds: env_parse(&["MCP_PRISM_CACHE_TTL_DAILY_SECONDS"]).unwrap_or(3600),
            monthly_ttl_seconds: env_parse(&["MCP_PRISM_CACHE_TTL_MONTHLY_SECONDS"])
                .unwrap_or(86_400),
            yearly_ttl_seconds: env_parse(&["MCP_PRISM_CACHE_TTL_YEARLY_SECONDS"])
                .unwrap_or(2_592_000),
        }
    }

    pub fn ttl_for(&self, search_type: &SearchType) -> u64 {
        match search_type {
            SearchType::Maps => self.realtime_ttl_seconds,
            SearchType::Finance => self.daily_ttl_seconds,
            SearchType::Government | SearchType::Academic => self.monthly_ttl_seconds,
            SearchType::Company | SearchType::Patent => self.yearly_ttl_seconds,
            SearchType::Auto | SearchType::Web | SearchType::News => self.ttl_seconds,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RateLimitConfig {
    pub client_capacity: f64,
    pub client_refill_per_second: f64,
    pub provider_capacity_default: f64,
    pub provider_refill_per_second_default: f64,
}

impl RateLimitConfig {
    fn from_env() -> Self {
        let client_rpm = env_parse::<f64>(&["MCP_PRISM_CLIENT_RPM"]).unwrap_or(120.0);
        let provider_rpm = env_parse::<f64>(&["MCP_PRISM_PROVIDER_DEFAULT_RPM"]).unwrap_or(60.0);
        Self {
            client_capacity: client_rpm.max(1.0),
            client_refill_per_second: (client_rpm / 60.0).max(0.1),
            provider_capacity_default: provider_rpm.max(1.0),
            provider_refill_per_second_default: (provider_rpm / 60.0).max(0.1),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ObservabilityConfig {
    pub metrics_enabled: bool,
}

impl ObservabilityConfig {
    fn from_env() -> Self {
        Self {
            metrics_enabled: env_bool(&["MCP_PRISM_ENABLE_METRICS"]).unwrap_or(true),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderConfigs {
    pub brave: ProviderConfig,
    pub tavily: ProviderConfig,
    pub zhipu: ProviderConfig,
    pub metaso: ProviderConfig,
    pub pubmed: ProviderConfig,
    pub openalex: ProviderConfig,
    pub amap: ProviderConfig,
    pub finance_mcp: ProviderConfig,
    pub github_rest: ProviderConfig,
    pub github_graphql: ProviderConfig,
    pub datagov: ProviderConfig,
    pub openfda: ProviderConfig,
    pub census: ProviderConfig,
    pub remote_mcp: Vec<RemoteMcpServerConfig>,
}

impl ProviderConfigs {
    fn from_env() -> Self {
        Self {
            remote_mcp: parse_remote_mcp_servers(),
            brave: ProviderConfig::new(
                "brave",
                "Brave Search",
                "search",
                true,
                vec![SearchType::Web, SearchType::News],
                env_first(&["BRAVE_BASE_URL"]).or(Some("https://api.search.brave.com".to_string())),
                secret_from_aliases(&["BRAVE_API_KEY", "BRAVE_SEARCH_API_KEY"]),
                Some(
                    "Official endpoint group: /res/v1/web/search, /res/v1/news/search".to_string(),
                ),
            ),
            tavily: ProviderConfig::new(
                "tavily",
                "Tavily",
                "search",
                true,
                vec![SearchType::Web, SearchType::News, SearchType::Finance],
                env_first(&["TAVILY_BASE_URL"]).or(Some("https://api.tavily.com".to_string())),
                secret_from_aliases(&["TAVILY_API_KEY"]),
                Some(
                    "Official endpoint group: /search, /extract, /crawl, /map, /research"
                        .to_string(),
                ),
            ),
            zhipu: ProviderConfig::new(
                "zhipu",
                "Zhipu Web Search",
                "search",
                true,
                vec![SearchType::Web, SearchType::News, SearchType::Finance],
                env_first(&["ZHIPU_BASE_URL"]).or(Some("https://open.bigmodel.cn".to_string())),
                secret_from_aliases(&["ZHIPU_API_KEY", "BIGMODEL_API_KEY"]),
                Some("Official endpoint: /api/paas/v4/web_search".to_string()),
            ),
            metaso: ProviderConfig::new(
                "metaso",
                "Metaso Search",
                "search",
                true,
                vec![SearchType::Web, SearchType::Academic],
                env_first(&["METASO_BASE_URL"]).or(Some("https://metaso.cn".to_string())),
                secret_from_aliases(&["METASO_API_KEY"]),
                Some(
                    "Experimental module; upstream documentation is sparse and fully configurable."
                        .to_string(),
                ),
            ),
            pubmed: ProviderConfig::new(
                "pubmed",
                "PubMed",
                "academic",
                false,
                vec![SearchType::Academic],
                env_first(&["PUBMED_BASE_URL", "NCBI_BASE_URL"]).or(Some(
                    "https://eutils.ncbi.nlm.nih.gov/entrez/eutils".to_string(),
                )),
                secret_from_aliases(&["NCBI_API_KEY", "PUBMED_API_KEY"]),
                Some("Official E-utilities flow: esearch.fcgi + esummary.fcgi".to_string()),
            ),
            openalex: ProviderConfig::new(
                "openalex",
                "OpenAlex",
                "academic",
                false,
                vec![SearchType::Academic],
                env_first(&["OPENALEX_BASE_URL"]).or(Some("https://api.openalex.org".to_string())),
                secret_from_aliases(&["OPENALEX_API_KEY"]),
                Some(
                    "Public API; OPENALEX_EMAIL can be supplied for polite pool access."
                        .to_string(),
                ),
            ),
            amap: ProviderConfig::new(
                "amap",
                "Amap Web Service",
                "maps",
                true,
                vec![SearchType::Maps],
                env_first(&["AMAP_BASE_URL"]).or(Some("https://restapi.amap.com/v3".to_string())),
                secret_from_aliases(&["AMAP_API_KEY", "GAODE_API_KEY"]),
                Some(
                    "Primary operations: place/text, geocode/geo, weather/weatherInfo, distance"
                        .to_string(),
                ),
            ),
            finance_mcp: ProviderConfig::new(
                "finance_mcp",
                "FinanceMCP Bridge",
                "finance",
                false,
                vec![SearchType::Finance],
                env_first(&["FINANCE_MCP_URL"]),
                secret_from_aliases(&["FINANCE_MCP_TOKEN", "TUSHARE_TOKEN"]),
                Some("Bridge module for upstream HTTP/MCP-compatible finance service.".to_string()),
            ),
            github_rest: ProviderConfig::new(
                "github_rest",
                "GitHub REST Search",
                "business",
                true,
                vec![SearchType::Web, SearchType::Company],
                env_first(&["GITHUB_BASE_URL"]).or(Some("https://api.github.com".to_string())),
                secret_from_aliases(&["GITHUB_TOKEN", "GITHUB_PAT"]),
                Some("REST search endpoints for repositories, code, issues and users.".to_string()),
            ),
            github_graphql: ProviderConfig::new(
                "github_graphql",
                "GitHub GraphQL Search",
                "business",
                true,
                vec![SearchType::Web, SearchType::Company],
                env_first(&["GITHUB_GRAPHQL_URL"])
                    .or(Some("https://api.github.com/graphql".to_string())),
                secret_from_aliases(&["GITHUB_TOKEN", "GITHUB_PAT"]),
                Some("GraphQL search endpoint for repository and user research.".to_string()),
            ),
            datagov: ProviderConfig::new(
                "datagov",
                "Data.gov CKAN",
                "government",
                false,
                vec![SearchType::Government],
                env_first(&["DATAGOV_BASE_URL"])
                    .or(Some("https://catalog.data.gov/api/3/action".to_string())),
                secret_from_aliases(&["DATAGOV_API_KEY"]),
                Some("CKAN metadata search via package_search.".to_string()),
            ),
            openfda: ProviderConfig::new(
                "openfda",
                "openFDA",
                "government",
                false,
                vec![SearchType::Government, SearchType::Academic],
                env_first(&["OPENFDA_BASE_URL"]).or(Some("https://api.fda.gov".to_string())),
                secret_from_aliases(&["OPENFDA_API_KEY"]),
                Some("Elasticsearch-style public datasets for drug, device and food.".to_string()),
            ),
            census: ProviderConfig::new(
                "census",
                "U.S. Census Bureau",
                "government",
                false,
                vec![SearchType::Government],
                env_first(&["CENSUS_BASE_URL"]).or(Some("https://api.census.gov/data".to_string())),
                secret_from_aliases(&["CENSUS_API_KEY"]),
                Some("Public tabular datasets via /{year}/{dataset} endpoints.".to_string()),
            ),
        }
    }

    pub fn catalog(&self) -> Vec<ProviderCatalogEntry> {
        let mut entries: Vec<ProviderCatalogEntry> = [
            &self.brave,
            &self.tavily,
            &self.zhipu,
            &self.metaso,
            &self.pubmed,
            &self.openalex,
            &self.amap,
            &self.finance_mcp,
            &self.github_rest,
            &self.github_graphql,
            &self.datagov,
            &self.openfda,
            &self.census,
        ]
        .into_iter()
        .map(ProviderConfig::as_catalog_entry)
        .collect();
        for server in &self.remote_mcp {
            entries.push(ProviderCatalogEntry {
                id: server.id.clone(),
                title: server
                    .title
                    .clone()
                    .unwrap_or_else(|| format!("Remote MCP: {}", server.id)),
                category: "remote".to_string(),
                available: !server.url.trim().is_empty(),
                base_url: Some(server.url.clone()),
                capabilities: server.search_types.clone(),
                requires_api_key: false,
                notes: Some(
                    "Generic remote MCP endpoint adapter (JSON-RPC passthrough).".to_string(),
                ),
            });
        }
        entries
    }
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub requires_api_key: bool,
    pub capabilities: Vec<SearchType>,
    pub base_url: Option<String>,
    pub api_key: Option<SecretString>,
    pub enabled: bool,
    pub notes: Option<String>,
    pub extra_identity: Option<String>,
    pub rpm: f64,
}

impl ProviderConfig {
    #[allow(clippy::too_many_arguments)]
    fn new(
        id: &'static str,
        title: &'static str,
        category: &'static str,
        requires_api_key: bool,
        capabilities: Vec<SearchType>,
        base_url: Option<String>,
        api_key: Option<SecretString>,
        notes: Option<String>,
    ) -> Self {
        let enabled = env_bool(&[&format!(
            "MCP_PRISM_PROVIDER_{}_ENABLED",
            id.to_ascii_uppercase()
        )])
        .unwrap_or(true);
        let extra_identity = match id {
            "openalex" => env_first(&["OPENALEX_EMAIL"]),
            "pubmed" => env_first(&["NCBI_EMAIL", "PUBMED_EMAIL"]),
            _ => None,
        };
        let rpm = env_parse(&[&format!(
            "MCP_PRISM_PROVIDER_{}_RPM",
            id.to_ascii_uppercase()
        )])
        .unwrap_or(60.0);

        Self {
            id,
            title,
            category,
            requires_api_key,
            capabilities,
            base_url,
            api_key,
            enabled,
            notes,
            extra_identity,
            rpm,
        }
    }

    pub fn is_available(&self) -> bool {
        if !self.enabled {
            return false;
        }

        let has_base = self.base_url.is_some();
        let has_auth = if self.requires_api_key {
            self.api_key.is_some()
        } else {
            self.base_url.is_some()
        };

        has_base && has_auth
    }

    pub fn as_catalog_entry(&self) -> ProviderCatalogEntry {
        ProviderCatalogEntry {
            id: self.id.to_string(),
            title: self.title.to_string(),
            category: self.category.to_string(),
            available: self.is_available(),
            base_url: self.base_url.clone(),
            capabilities: self.capabilities.clone(),
            requires_api_key: self.requires_api_key,
            notes: self.notes.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum LogFormat {
    Json,
    Pretty,
}

impl LogFormat {
    fn from_env() -> Self {
        match env_first(&["MCP_PRISM_LOG_FORMAT"])
            .unwrap_or_else(|| "pretty".to_string())
            .as_str()
        {
            "json" => Self::Json,
            _ => Self::Pretty,
        }
    }
}

/// 配置驱动的 stdio 型 MCP provider。
///
/// 从 JSON 文件加载（`MCP_PRISM_STDIO_PROVIDERS_FILE`，默认 `config/prism/stdio_providers.json`）。
/// 新增/移除 stdio MCP 只需编辑该文件 + 重启 prism，无需重编译。
/// `search_capable=true` 的 provider 接入 `unified_search`（supports/execute 映射搜索）；
/// `search_capable=false` 的 provider 仅做**工具透传**（tools/list 聚合 + tools/call 转发）。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct StdioProviderConfig {
    pub id: String,
    pub title: String,
    pub category: String,
    /// 子进程命令（如 `node`、`python3`）
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 是否接入 unified_search（搜索型 stdio MCP）
    #[serde(default)]
    pub search_capable: bool,
    /// 搜索型时声明支持的 SearchType（web/news/academic/finance/...）
    #[serde(default)]
    pub search_types: Vec<String>,
    /// 搜索型执行时调用的 MCP 工具名（不含 `<id>__` 前缀；缺省 web-search）
    /// CHG-20260925 BUG-4: 各 provider 搜索工具命名不一，声明式映射。
    #[serde(default)]
    pub search_tool: Option<String>,
    #[serde(default = "default_rpm")]
    pub rpm: f64,
}

fn default_enabled() -> bool {
    true
}

fn default_rpm() -> f64 {
    30.0
}

impl StdioProviderConfig {
    /// 从 JSON 文件加载（兼容顶层为数组 或 `{"providers":[...]}` 两种格式）。
    pub fn load_all() -> Vec<Self> {
        let path = env_first(&["MCP_PRISM_STDIO_PROVIDERS_FILE"])
            .unwrap_or_else(|| "config/prism/stdio_providers.json".to_string());
        let content = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(_) => return vec![],
        };
        if let Ok(list) = serde_json::from_str::<Vec<Self>>(&content) {
            return list;
        }
        #[derive(Deserialize)]
        struct Wrapper {
            #[serde(default)]
            providers: Vec<StdioProviderConfig>,
        }
        match serde_json::from_str::<Wrapper>(&content) {
            Ok(wrapper) => wrapper.providers,
            Err(error) => {
                tracing::warn!(
                    "stdio_providers parse error at {path}: {error}; falling back to empty list"
                );
                vec![]
            }
        }
    }

    pub fn is_available(&self) -> bool {
        self.enabled
    }

    pub fn capabilities(&self) -> Vec<SearchType> {
        self.search_types
            .iter()
            .filter_map(|value| match value.as_str() {
                "web" => Some(SearchType::Web),
                "news" => Some(SearchType::News),
                "academic" => Some(SearchType::Academic),
                "finance" => Some(SearchType::Finance),
                "company" => Some(SearchType::Company),
                "patent" => Some(SearchType::Patent),
                "government" => Some(SearchType::Government),
                "maps" => Some(SearchType::Maps),
                _ => None,
            })
            .collect()
    }

    pub fn catalog_entry(&self) -> ProviderCatalogEntry {
        ProviderCatalogEntry {
            id: self.id.clone(),
            title: self.title.clone(),
            category: self.category.clone(),
            available: self.is_available(),
            base_url: None,
            capabilities: self.capabilities(),
            requires_api_key: false,
            notes: Some(format!("stdio MCP: {}", self.command)),
        }
    }
}

pub fn env_first(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| env::var(key).ok())
        .filter(|value| !value.trim().is_empty())
}

pub fn secret_from_aliases(keys: &[&str]) -> Option<SecretString> {
    env_first(keys).map(|value| SecretString::new(value.into_boxed_str()))
}

pub fn env_bool(keys: &[&str]) -> Option<bool> {
    env_first(keys).map(|raw| matches!(raw.as_str(), "1" | "true" | "TRUE" | "yes" | "on"))
}

/// 把 stdio provider 列表写回 JSON（`0600`，temp + rename 原子替换）。
///
/// 供 M12「新增/编辑 MCP」使用：写完后再对该 provider 做单项热重启即可生效。
pub fn write_stdio_providers(
    path: &str,
    providers: &[StdioProviderConfig],
) -> AppResult<()> {
    use std::{io::Write, path::Path};

    let target = Path::new(path);
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| AppError::Config(format!("create {}: {err}", parent.display())))?;
    }
    let body = serde_json::to_string_pretty(providers)?;
    let temp = target.with_extension("json.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|err| AppError::Config(format!("open {}: {err}", temp.display())))?;
        file.write_all(body.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|err| AppError::Config(format!("write {}: {err}", temp.display())))?;
    }
    std::fs::rename(&temp, target)
        .map_err(|err| AppError::Config(format!("rename to {}: {err}", target.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// stdio provider 配置文件路径（与 `load_all` 同一套 env 解析）。
pub fn stdio_providers_path() -> String {
    env_first(&["MCP_PRISM_STDIO_PROVIDERS_FILE"])
        .unwrap_or_else(|| "config/prism/stdio_providers.json".to_string())
}

pub fn env_parse<T: FromStr>(keys: &[&str]) -> Option<T> {
    env_first(keys).and_then(|raw| raw.parse::<T>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_rt() {
        // M9：远程 MCP 从 .env Base64 迁出后，必须能原子落盘且权限 0600。
        let dir = std::env::temp_dir().join(format!("prism-remote-test-{}", std::process::id()));
        let path = dir.join("remote_providers.json");
        let path_str = path.to_string_lossy().to_string();

        let servers = vec![RemoteMcpServerConfig {
            id: "probe".to_string(),
            title: Some("Probe".to_string()),
            url: "https://example.invalid/mcp".to_string(),
            fallback_url: Some("https://fallback.example.invalid/mcp".to_string()),
            danger_accept_invalid_certs: false,
            headers: BTreeMap::new(),
            search_types: vec![],
            search_tool: None,
            query_arg: None,
            limit_arg: None,
            rpm: 60.0,
        }];
        write_remote_providers(&path_str, &servers).expect("write");

        assert!(path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "remote MCP holds credentials, must be 0600");
        }

        let raw = std::fs::read_to_string(&path).expect("read");
        let parsed: Vec<RemoteMcpServerConfig> = serde_json::from_str(&raw).expect("parse");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "probe");
    }

    #[test]
    fn remote_path_default() {
        // 默认路径必须落在 config/prism/ 下（已 gitignore）
        let default = remote_providers_path();
        assert!(
            default.contains("config/prism/"),
            "default path should live under config/prism/, got: {default}"
        );
    }
}
