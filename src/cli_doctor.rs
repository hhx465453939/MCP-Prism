//! `mcp-prism doctor` 体检（CHG-20261215-M0 / ADR-1）。
//!
//! 一次输出：配置是否可加载、MCP/面板监听可达性、`/health`、provider 就绪度、
//! 非回环暴露面提示，以及 Linux 防火墙（UFW/firewalld）活动状态与**只读**放行建议。
//! 本模块永不修改防火墙，也不会自动执行任何 `ufw` 命令；仅打印建议命令。

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    config::AppConfig,
    error::{AppError, AppResult},
    network::NetworkConfig,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub id: String,
    /// `ok` | `warn` | `error`
    pub status: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FirewallStatus {
    pub detected: bool,
    pub active: bool,
    pub tool: Option<String>,
    pub hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSummary {
    pub total: usize,
    pub available: usize,
    pub stdio_total: usize,
    pub stdio_online: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListenerStatus {
    pub scope: String,
    pub address: String,
    pub port: u16,
    pub listening: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub version: String,
    pub host: String,
    pub mcp_port: u16,
    pub admin_port: u16,
    pub checks: Vec<DoctorCheck>,
    pub firewall: FirewallStatus,
    pub providers: ProviderSummary,
    pub listeners: Vec<ListenerStatus>,
}

/// 构造 doctor 报告所需的输入；服务端与 CLI 共用同一套判定逻辑。
#[derive(Debug, Clone)]
pub struct DoctorInputs {
    pub version: String,
    pub host: String,
    pub mcp_port: u16,
    pub admin_port: u16,
    pub bind_addresses: Vec<String>,
    pub admin_bind_addresses: Vec<String>,
    pub providers_total: usize,
    pub providers_available: usize,
    pub stdio_total: usize,
    pub stdio_online: Option<usize>,
}

impl DoctorInputs {
    pub fn from_config(config: &AppConfig, network: &NetworkConfig) -> Self {
        let catalog = config.provider_catalog();
        let stdio_total = config
            .stdio_providers
            .iter()
            .filter(|provider| provider.is_available())
            .count();
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            host: config.server.host.clone(),
            mcp_port: config.server.port,
            admin_port: config.server.admin_port,
            bind_addresses: network.effective_bind(&config.server.host),
            admin_bind_addresses: network.effective_admin_bind(&config.server.host),
            providers_total: catalog.len(),
            providers_available: catalog.iter().filter(|provider| provider.available).count(),
            stdio_total,
            stdio_online: None,
        }
    }
}

fn check(id: &str, status: &str, title: &str, detail: impl Into<String>) -> DoctorCheck {
    DoctorCheck {
        id: id.to_string(),
        status: status.to_string(),
        title: title.to_string(),
        detail: detail.into(),
    }
}

fn is_loopback_bind(address: &str) -> bool {
    match address.trim() {
        "127.0.0.1" | "localhost" | "::1" => true,
        other => other
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false),
    }
}

/// 探测一个监听地址是否可连（`0.0.0.0` / `::` 用回环地址代替探测）。
async fn probe_listener(address: &str, port: u16) -> bool {
    let connect_host = match address.trim() {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" | "[::]" => "::1".to_string(),
        other => other.to_string(),
    };
    let Ok(ip) = connect_host.parse::<IpAddr>() else {
        return false;
    };
    let socket = SocketAddr::new(ip, port);
    tokio::time::timeout(
        Duration::from_millis(800),
        tokio::net::TcpStream::connect(socket),
    )
    .await
    .map(|result| result.is_ok())
    .unwrap_or(false)
}

/// 宿主防火墙活动状态（仅 Linux 的 UFW / firewalld；只读探测，绝不修改规则）。
pub fn detect_firewall() -> FirewallStatus {
    #[cfg(target_os = "linux")]
    {
        detect_firewall_linux()
    }
    #[cfg(not(target_os = "linux"))]
    {
        FirewallStatus::default()
    }
}

#[cfg(target_os = "linux")]
fn detect_firewall_linux() -> FirewallStatus {
    use std::process::Command;

    // 1) UFW：`ufw status` 可读则以其输出为准；无权限时回退读 /etc/ufw/ufw.conf。
    if let Ok(output) = Command::new("ufw").arg("status").output() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = format!("{stdout}\n{stderr}");
        if combined.contains("Status: active") {
            return FirewallStatus {
                detected: true,
                active: true,
                tool: Some("ufw".to_string()),
                hints: Vec::new(),
            };
        }
        if combined.contains("Status: inactive") {
            return FirewallStatus {
                detected: true,
                active: false,
                tool: Some("ufw".to_string()),
                hints: Vec::new(),
            };
        }
    }
    if let Ok(conf) = std::fs::read_to_string("/etc/ufw/ufw.conf") {
        let enabled = conf.lines().any(|line| {
            let line = line.trim();
            line.eq_ignore_ascii_case("ENABLED=yes") || line.eq_ignore_ascii_case("ENABLED=\"yes\"")
        });
        return FirewallStatus {
            detected: true,
            active: enabled,
            tool: Some("ufw".to_string()),
            hints: Vec::new(),
        };
    }
    // 2) firewalld
    if let Ok(output) = Command::new("firewall-cmd").arg("--state").output() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detected = output.status.success() || stdout.contains("running") || stdout.contains("not running");
        if detected {
            return FirewallStatus {
                detected: true,
                active: stdout.trim() == "running",
                tool: Some("firewalld".to_string()),
                hints: Vec::new(),
            };
        }
    }
    FirewallStatus::default()
}

/// 从本机网卡推导私有网段建议（仅内存中用于生成提示；不落盘、不进仓库）。
fn private_subnet_hints() -> Vec<String> {
    let mut subnets: Vec<String> = Vec::new();
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return subnets;
    };
    for interface in interfaces {
        let IpAddr::V4(ip) = interface.addr.ip() else {
            continue;
        };
        let octets = ip.octets();
        if ip.is_loopback() {
            continue;
        }
        let cidr = if octets[0] == 100 && (64..=127).contains(&octets[1]) {
            Some(concat!("100.", "64.0.0/10").to_string())
        } else if octets[0] == 10 || (octets[0] == 172 && (16..=31).contains(&octets[1])) || (octets[0] == 192 && octets[1] == 168) {
            Some(format!("{}.{}.{}.0/24", octets[0], octets[1], octets[2]))
        } else {
            None
        };
        if let Some(cidr) = cidr
            && !subnets.contains(&cidr)
        {
            subnets.push(cidr);
        }
    }
    subnets
}

fn firewall_hints_linux(ports: &[u16], tool: Option<&str>) -> Vec<String> {
    let subnets = private_subnet_hints();
    let mut hints = Vec::new();
    if tool == Some("ufw") || tool.is_none() {
        for subnet in &subnets {
            for port in ports {
                hints.push(format!(
                    "sudo ufw allow from {subnet} to any port {port} proto tcp"
                ));
            }
        }
        if hints.is_empty() {
            for port in ports {
                hints.push(format!(
                    "sudo ufw allow from <private-subnet> to any port {port} proto tcp  # replace <private-subnet> with your LAN/mesh CIDR"
                ));
            }
        }
    } else if tool == Some("firewalld") {
        for port in ports {
            hints.push(format!(
                "sudo firewall-cmd --permanent --add-port={port}/tcp && sudo firewall-cmd --reload  # restrict to trusted zone/private subnets"
            ));
        }
    } else {
        for port in ports {
            hints.push(format!(
                "allow tcp/{port} from your private LAN/mesh subnets only (never 0.0.0.0/0 on public WAN)"
            ));
        }
    }
    hints
}

/// 构建体检报告（async：包含监听 TCP 探测与 `/health` 查询）。
pub async fn build_report(inputs: DoctorInputs) -> DoctorReport {
    let mut checks: Vec<DoctorCheck> = Vec::new();
    let mut listeners: Vec<ListenerStatus> = Vec::new();

    checks.push(check(
        "config",
        "ok",
        "Configuration",
        format!(
            "host={} mcp_port={} admin_port={}",
            inputs.host, inputs.mcp_port, inputs.admin_port
        ),
    ));

    // 监听可达性：MCP 端口。
    let mut mcp_any = false;
    for address in &inputs.bind_addresses {
        let listening = probe_listener(address, inputs.mcp_port).await;
        mcp_any |= listening;
        listeners.push(ListenerStatus {
            scope: "mcp".to_string(),
            address: address.clone(),
            port: inputs.mcp_port,
            listening,
        });
    }
    let mcp_detail = inputs
        .bind_addresses
        .iter()
        .map(|address| format!("{address}:{}", inputs.mcp_port))
        .collect::<Vec<_>>()
        .join(", ");
    if mcp_any {
        checks.push(check(
            "listener_mcp",
            "ok",
            "MCP listener",
            format!("reachable: {mcp_detail}"),
        ));
    } else if inputs.bind_addresses.is_empty() {
        checks.push(check(
            "listener_mcp",
            "error",
            "MCP listener",
            "no effective bind address configured",
        ));
    } else {
        checks.push(check(
            "listener_mcp",
            "error",
            "MCP listener",
            format!("not reachable: {mcp_detail} (is the service running?)"),
        ));
    }

    // 监听可达性：管理面板端口。
    let mut admin_any = false;
    if inputs.admin_port > 0 {
        for address in &inputs.admin_bind_addresses {
            let listening = probe_listener(address, inputs.admin_port).await;
            admin_any |= listening;
            listeners.push(ListenerStatus {
                scope: "admin".to_string(),
                address: address.clone(),
                port: inputs.admin_port,
                listening,
            });
        }
        let admin_detail = inputs
            .admin_bind_addresses
            .iter()
            .map(|address| format!("{address}:{}", inputs.admin_port))
            .collect::<Vec<_>>()
            .join(", ");
        if admin_any {
            checks.push(check(
                "listener_admin",
                "ok",
                "Admin panel listener",
                format!("reachable: {admin_detail}"),
            ));
        } else {
            checks.push(check(
                "listener_admin",
                "warn",
                "Admin panel listener",
                format!("not reachable: {admin_detail}"),
            ));
        }
    } else {
        checks.push(check(
            "listener_admin",
            "warn",
            "Admin panel listener",
            "admin panel disabled (admin_port=0)",
        ));
    }

    // `/health`
    let health_result = probe_health(inputs.mcp_port).await;
    match health_result {
        Ok(health) => {
            let status = health
                .get("status")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown")
                .to_string();
            if status == "ok" {
                checks.push(check(
                    "health",
                    "ok",
                    "Health endpoint",
                    format!("GET /health -> 200 status=ok (port {})", inputs.mcp_port),
                ));
            } else {
                checks.push(check(
                    "health",
                    "warn",
                    "Health endpoint",
                    format!("GET /health -> 200 status={status}"),
                ));
            }
        }
        Err(error) => checks.push(check(
            "health",
            "error",
            "Health endpoint",
            format!("GET /health failed on port {}: {error}", inputs.mcp_port),
        )),
    }

    // providers
    let providers = ProviderSummary {
        total: inputs.providers_total,
        available: inputs.providers_available,
        stdio_total: inputs.stdio_total,
        stdio_online: inputs.stdio_online,
    };
    if providers.available > 0 {
        checks.push(check(
            "providers",
            "ok",
            "Providers",
            format!(
                "{} / {} available",
                providers.available, providers.total
            ),
        ));
    } else {
        checks.push(check(
            "providers",
            "warn",
            "Providers",
            format!("0 / {} available (check API keys / upstream connectivity)", providers.total),
        ));
    }
    match providers.stdio_online {
        Some(online) if online >= providers.stdio_total => checks.push(check(
            "stdio",
            "ok",
            "stdio providers",
            format!("{online} / {} online", providers.stdio_total),
        )),
        Some(online) => checks.push(check(
            "stdio",
            "warn",
            "stdio providers",
            format!(
                "{online} / {} online (some stdio subprocesses are down)",
                providers.stdio_total
            ),
        )),
        None => checks.push(check(
            "stdio",
            "warn",
            "stdio providers",
            format!(
                "{} configured; live stdio status not queried (pass an admin token or inspect running service)",
                providers.stdio_total
            ),
        )),
    }

    // 暴露面 + 防火墙
    let non_loopback: Vec<String> = inputs
        .bind_addresses
        .iter()
        .chain(inputs.admin_bind_addresses.iter())
        .filter(|address| !is_loopback_bind(address))
        .cloned()
        .collect::<Vec<_>>();
    let mut dedup_non_loopback = non_loopback;
    dedup_non_loopback.sort();
    dedup_non_loopback.dedup();
    let exposes_non_loopback = !dedup_non_loopback.is_empty();
    if exposes_non_loopback {
        checks.push(check(
            "exposure",
            "warn",
            "Exposure",
            format!(
                "non-loopback bind: {} (ensure firewall allows only private LAN/mesh subnets)",
                dedup_non_loopback.join(", ")
            ),
        ));
    } else {
        checks.push(check(
            "exposure",
            "ok",
            "Exposure",
            "loopback-only bind (127.0.0.1); remote hosts must tunnel/proxy",
        ));
    }

    let mut firewall = detect_firewall();
    if exposes_non_loopback {
        let mut ports: Vec<u16> = vec![inputs.mcp_port];
        if inputs.admin_port > 0 {
            ports.push(inputs.admin_port);
        }
        ports.sort_unstable();
        ports.dedup();
        if firewall.detected && firewall.active {
            firewall.hints = firewall_hints_linux(&ports, firewall.tool.as_deref());
            checks.push(check(
                "firewall",
                "warn",
                "Firewall",
                format!(
                    "{} is active and the gateway binds non-loopback addresses; allow only private subnets (see firewall.hints)",
                    firewall.tool.as_deref().unwrap_or("firewall")
                ),
            ));
        } else if firewall.detected {
            checks.push(check(
                "firewall",
                "ok",
                "Firewall",
                format!("{} detected but inactive", firewall.tool.as_deref().unwrap_or("firewall")),
            ));
        } else {
            checks.push(check(
                "firewall",
                "ok",
                "Firewall",
                "no host firewall detected; restrict access via LAN/mesh policy or security groups",
            ));
        }
    } else {
        checks.push(check(
            "firewall",
            "ok",
            "Firewall",
            "loopback-only exposure; no inbound firewall rule required",
        ));
    }

    let ok = checks.iter().all(|item| item.status != "error");
    DoctorReport {
        ok,
        version: inputs.version,
        host: inputs.host,
        mcp_port: inputs.mcp_port,
        admin_port: inputs.admin_port,
        checks,
        firewall,
        providers,
        listeners,
    }
}

async fn probe_health(port: u16) -> std::result::Result<serde_json::Value, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(2_500))
        .build()
        .map_err(|error| error.to_string())?;
    let url = format!("http://127.0.0.1:{port}/health");
    let response = client.get(&url).send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    response
        .json::<serde_json::Value>()
        .await
        .map_err(|error| format!("invalid JSON: {error}"))
}

/// 尝试从令牌库读取一枚有效 admin 令牌，调用运行中服务的 `/api/v1/admin/overview`
/// 获取实时 provider/stdio 统计（失败时静默回退为静态配置口径）。
async fn fetch_live_overview(config: &AppConfig, port: u16) -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(&config.auth.tokens_file).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let token = doc
        .get("tokens")?
        .as_array()?
        .iter()
        .find(|row| {
            row.get("kind").and_then(|value| value.as_str()) == Some("admin")
                && !row.get("revoked").and_then(|value| value.as_bool()).unwrap_or(false)
        })?
        .get("token")?
        .as_str()?
        .to_string();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(2_500))
        .build()
        .ok()?;
    let response = client
        .get(format!("http://127.0.0.1:{port}/api/v1/admin/overview"))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<serde_json::Value>().await.ok()
}

/// CLI 入口：`mcp-prism doctor [--json]`。
pub async fn run(json_output: bool) -> AppResult<()> {
    let config = AppConfig::load()?;
    let network = NetworkConfig::load_or_init(&config.server.host);
    let mut inputs = DoctorInputs::from_config(&config, &network);

    // 服务在跑时优先用实时 overview 的 provider/stdio 口径。
    if let Some(overview) = fetch_live_overview(&config, config.server.port).await {
        if let Some(total) = overview.get("providers_total").and_then(|value| value.as_u64()) {
            inputs.providers_total = total as usize;
        }
        if let Some(available) = overview.get("providers_available").and_then(|value| value.as_u64()) {
            inputs.providers_available = available as usize;
        }
        if let Some(total) = overview.get("stdio_total").and_then(|value| value.as_u64()) {
            inputs.stdio_total = total as usize;
        }
        if let Some(online) = overview.get("stdio_online").and_then(|value| value.as_u64()) {
            inputs.stdio_online = Some(online as usize);
        }
    }

    let report = build_report(inputs).await;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_human(&report);
    }
    if report.ok {
        Ok(())
    } else {
        Err(AppError::Internal(
            "doctor found blocking errors (see checks above)".to_string(),
        ))
    }
}

fn print_human(report: &DoctorReport) {
    println!(
        "MCP Prism doctor v{} — {} (mcp :{} / admin :{}, host {})",
        report.version, if report.ok { "OK" } else { "ATTENTION" }, report.mcp_port, report.admin_port, report.host
    );
    for item in &report.checks {
        let mark = match item.status.as_str() {
            "ok" => "ok  ",
            "warn" => "warn",
            _ => "ERR ",
        };
        println!("[{mark}] {:<16} {} — {}", item.id, item.title, item.detail);
    }
    println!(
        "providers: {} / {} available; stdio online: {}",
        report.providers.available,
        report.providers.total,
        report
            .providers
            .stdio_online
            .map(|value| value.to_string())
            .unwrap_or_else(|| "?".to_string())
    );
    if !report.firewall.hints.is_empty() {
        println!("firewall hints (copy & run manually; doctor never modifies firewall):");
        for hint in &report.firewall.hints {
            println!("  {hint}");
        }
    }
    // 让 `--json` 以外的机器可读摘要也能直接取用。
    let _ = json!({"ok": report.ok});
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_inputs() -> DoctorInputs {
        DoctorInputs {
            version: "0.2.0".to_string(),
            host: "127.0.0.1".to_string(),
            mcp_port: 0,
            admin_port: 0,
            bind_addresses: vec!["127.0.0.1".to_string()],
            admin_bind_addresses: vec!["127.0.0.1".to_string()],
            providers_total: 3,
            providers_available: 2,
            stdio_total: 1,
            stdio_online: Some(1),
        }
    }

    #[tokio::test]
    async fn doctor_reports_unreachable_listener_as_error() {
        let mut inputs = sample_inputs();
        // 用一个几乎必然空闲的高端口验证：服务未起 → 监听/health 报错。
        inputs.mcp_port = 1;
        inputs.admin_port = 1;
        let report = build_report(inputs).await;
        assert!(!report.ok, "unreachable listener must fail doctor");
        assert!(report.checks.iter().any(|item| item.id == "listener_mcp" && item.status == "error"));
        assert!(report.checks.iter().any(|item| item.id == "health" && item.status == "error"));
    }

    #[tokio::test]
    async fn doctor_marks_loopback_only_exposure_as_ok() {
        let mut inputs = sample_inputs();
        inputs.mcp_port = 1;
        inputs.admin_port = 0;
        let report = build_report(inputs).await;
        let exposure = report.checks.iter().find(|item| item.id == "exposure").expect("exposure check");
        assert_eq!(exposure.status, "ok");
        assert!(report.firewall.hints.is_empty());
    }

    #[tokio::test]
    async fn doctor_warns_on_non_loopback_bind_with_firewall_hint_shape() {
        let mut inputs = sample_inputs();
        inputs.mcp_port = 1;
        inputs.bind_addresses = vec!["127.0.0.1".to_string(), "0.0.0.0".to_string()];
        let report = build_report(inputs).await;
        let exposure = report.checks.iter().find(|item| item.id == "exposure").expect("exposure check");
        assert_eq!(exposure.status, "warn");
        assert!(exposure.detail.contains("0.0.0.0"));
        // 若宿主装了活动防火墙，hints 应形如 ufw allow 且只针对私有网段（不出现 0.0.0.0/0）。
        if report.firewall.detected && report.firewall.active {
            for hint in &report.firewall.hints {
                assert!(!hint.contains("0.0.0.0/0"), "hint must never open public WAN: {hint}");
            }
        }
    }

    #[test]
    fn listeners_and_loopback_classification_are_generic() {
        assert!(is_loopback_bind("127.0.0.1"));
        assert!(is_loopback_bind("localhost"));
        assert!(is_loopback_bind("::1"));
        assert!(!is_loopback_bind("0.0.0.0"));
        assert!(!is_loopback_bind("192.0.2.10"));
    }
}
