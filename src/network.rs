//! 网关暴露面配置与来源过滤（CHG-20261204 M11）。
//!
//! 设计目标（对应 PHASE2 指导书 §四 M11）：
//! - 监听地址、面板监听地址、来源 CIDR 白名单集中到 `config/prism/network.json`（`0600`）；
//! - 支持四种预设（localhost / lan / easytier / tailscale / all）与自由勾选；
//! - 来源过滤是**纯内存热生效**（改完立即拦/放，不重绑端口）；
//! - `allow_localhost_always` 硬保 `127.0.0.1` / `::1` 永不被误拒——这是防止
//!   「把三虾一鸭一起锁死」的最后一道保险。
//!
//! 注意：本模块只管**配置与判定**，不持有 socket（重绑在 `server.rs`）。

use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// 暴露面预设。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExposurePreset {
    /// 只绑回环：外部零暴露（本机 host 网络容器仍可访问）
    Localhost,
    /// 回环 + 局域网
    Lan,
    /// 回环 + EasyTier 专网
    Easytier,
    /// 回环 + Tailscale
    Tailscale,
    /// 监听 0.0.0.0
    All,
    /// 手动指定
    Custom,
}

impl ExposurePreset {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "localhost" => Ok(Self::Localhost),
            "lan" => Ok(Self::Lan),
            "easytier" => Ok(Self::Easytier),
            "tailscale" => Ok(Self::Tailscale),
            "all" => Ok(Self::All),
            "custom" => Ok(Self::Custom),
            other => Err(AppError::Validation(format!(
                "unknown preset: {other} (expected localhost|lan|easytier|tailscale|all|custom)"
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Localhost => "localhost",
            Self::Lan => "lan",
            Self::Easytier => "easytier",
            Self::Tailscale => "tailscale",
            Self::All => "all",
            Self::Custom => "custom",
        }
    }
}

/// 持久化的网络配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_preset")]
    pub preset: ExposurePreset,
    /// MCP 端口监听地址；空表示沿用 `.env` 的 `MCP_PRISM_HOST`
    #[serde(default)]
    pub bind_addresses: Vec<String>,
    /// 面板监听地址；空表示沿用 `bind_addresses`
    #[serde(default)]
    pub admin_bind_addresses: Vec<String>,
    #[serde(default = "default_true")]
    pub ip_allowlist_enabled: bool,
    /// 来源白名单（CIDR 或单 IP）
    #[serde(default)]
    pub allowed_cidrs: Vec<String>,
    /// 硬保回环永远可达
    #[serde(default = "default_true")]
    pub allow_localhost_always: bool,
}

fn default_version() -> u32 { 1 }
fn default_preset() -> ExposurePreset { ExposurePreset::Custom }
fn default_true() -> bool { true }

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            version: 1,
            preset: ExposurePreset::Custom,
            bind_addresses: Vec::new(),
            admin_bind_addresses: Vec::new(),
            ip_allowlist_enabled: false,
            allowed_cidrs: Vec::new(),
            allow_localhost_always: true,
        }
    }
}

impl NetworkConfig {
    /// 从磁盘读取；不存在时按 `.env` 的 host 初始化（不落盘）。
    pub fn load_or_init(env_host: &str) -> Self {
        let path = network_config_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(mut parsed) = serde_json::from_str::<NetworkConfig>(&raw)
        {
            parsed.normalize();
            return parsed;
        }
        let mut config = NetworkConfig::default();
        let host = env_host.trim();
        if host == "0.0.0.0" {
            config.preset = ExposurePreset::All;
            config.bind_addresses = vec!["0.0.0.0".to_string()];
            config.admin_bind_addresses = config.bind_addresses.clone();
        } else if !host.is_empty() {
            config.bind_addresses = vec![host.to_string()];
            config.admin_bind_addresses = config.bind_addresses.clone();
        }
        config
    }

    /// 生效的 MCP 监听地址（去重、去空）。
    pub fn effective_bind(&self, env_host: &str) -> Vec<String> {
        let list = if self.bind_addresses.is_empty() {
            vec![env_host.to_string()]
        } else {
            self.bind_addresses.clone()
        };
        dedup(list)
    }

    /// 生效的面板监听地址。
    pub fn effective_admin_bind(&self, env_host: &str) -> Vec<String> {
        if !self.admin_bind_addresses.is_empty() {
            return dedup(self.admin_bind_addresses.clone());
        }
        self.effective_bind(env_host)
    }

    fn normalize(&mut self) {
        self.bind_addresses = dedup(self.bind_addresses.clone());
        self.admin_bind_addresses = dedup(self.admin_bind_addresses.clone());
        self.allowed_cidrs = dedup(self.allowed_cidrs.clone());
    }

    /// 来源判定：`Ok` 放行，`Err` 拒绝（含原因，便于 403 回显）。
    pub fn check_source(&self, ip: IpAddr) -> Result<(), String> {
        if self.allow_localhost_always && ip.is_loopback() {
            return Ok(());
        }
        if !self.ip_allowlist_enabled {
            return Ok(());
        }
        if self.allowed_cidrs.is_empty() {
            return Err(format!("source {ip} not allowed (allowlist enabled but empty)"));
        }
        for entry in &self.allowed_cidrs {
            if cidr_contains(entry, ip) {
                return Ok(());
            }
        }
        Err(format!("source {ip} not in allowlist"))
    }

    /// 落盘（`0600`，temp + rename）。
    pub fn persist(&self) -> AppResult<()> {
        write_network_config(&network_config_path(), self)
    }
}

fn dedup(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in list {
        let trimmed = item.trim().to_string();
        if trimmed.is_empty() || out.contains(&trimmed) {
            continue;
        }
        out.push(trimmed);
    }
    out
}

/// 网络配置文件路径（可用 `MCP_PRISM_NETWORK_FILE` 覆盖）。
pub fn network_config_path() -> PathBuf {
    let path = std::env::var("MCP_PRISM_NETWORK_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "config/prism/network.json".to_string());
    PathBuf::from(path)
}

pub fn write_network_config(path: &Path, config: &NetworkConfig) -> AppResult<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|err| AppError::Config(format!("create {}: {err}", parent.display())))?;
    }
    let body = serde_json::to_string_pretty(config)?;
    let temp = path.with_extension("json.tmp");
    {
        let mut options = fs::OpenOptions::new();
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
    fs::rename(&temp, path)
        .map_err(|err| AppError::Config(format!("rename to {}: {err}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 解析 `a.b.c.d/len` 或单 IP，判断是否包含 `ip`。
pub fn cidr_contains(entry: &str, ip: IpAddr) -> bool {
    let entry = entry.trim();
    if entry.is_empty() {
        return false;
    }
    let (base, prefix) = match entry.split_once('/') {
        Some((base, prefix)) => (base, prefix.parse::<u8>().ok()),
        None => (entry, None),
    };
    let Ok(base_ip) = base.parse::<IpAddr>() else {
        return false;
    };

    match (base_ip, ip) {
        (IpAddr::V4(base), IpAddr::V4(candidate)) => {
            let bits = prefix.unwrap_or(32).min(32) as u32;
            if bits == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - bits);
            (u32::from(base) & mask) == (u32::from(candidate) & mask)
        }
        (IpAddr::V6(base), IpAddr::V6(candidate)) => {
            let bits = prefix.unwrap_or(128).min(128) as u32;
            if bits == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - bits);
            (u128::from(base) & mask) == (u128::from(candidate) & mask)
        }
        _ => false,
    }
}

/// 按预设推导监听地址（结合本机探测到的网卡）。
pub fn addresses_for_preset(preset: ExposurePreset) -> Vec<String> {
    let interfaces = crate::server::detect_interfaces();
    let pick = |kind: &str| -> Vec<String> {
        interfaces
            .iter()
            .filter(|item| item.kind == kind)
            .map(|item| item.ip.clone())
            .collect()
    };
    match preset {
        ExposurePreset::Localhost => vec!["127.0.0.1".to_string()],
        ExposurePreset::Lan => {
            let mut out = vec!["127.0.0.1".to_string()];
            out.extend(pick("lan"));
            out
        }
        ExposurePreset::Easytier => {
            let mut out = vec!["127.0.0.1".to_string()];
            out.extend(pick("easytier"));
            out
        }
        ExposurePreset::Tailscale => {
            let mut out = vec!["127.0.0.1".to_string()];
            out.extend(pick("tailscale"));
            out
        }
        ExposurePreset::All => vec!["0.0.0.0".to_string()],
        ExposurePreset::Custom => vec!["127.0.0.1".to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("ip")
    }

    fn quad(parts: [u8; 4]) -> String {
        format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3])
    }

    #[test]
    fn cidr_v4() {
        assert!(cidr_contains("192.168.1.0/24", ip("192.168.1.55")));
        assert!(!cidr_contains("192.168.1.0/24", ip(&quad([192, 168, 2, 55]))));
        assert!(cidr_contains("127.0.0.1/32", ip("127.0.0.1")));
        assert!(!cidr_contains("127.0.0.1/32", ip("127.0.0.2")));
        assert!(cidr_contains(&format!("{}/8", quad([10, 0, 0, 0])), ip(&quad([10, 9, 9, 9]))));
        assert!(cidr_contains(&quad([10, 144, 0, 5]), ip(&quad([10, 144, 0, 5]))));
        assert!(!cidr_contains(&quad([10, 144, 0, 5]), ip(&quad([10, 144, 0, 6]))));
    }

    #[test]
    fn lo_always_ok() {
        let config = NetworkConfig {
            ip_allowlist_enabled: true,
            allowed_cidrs: vec![format!("{}/8", quad([10, 0, 0, 0]))],
            ..NetworkConfig::default()
        };
        assert!(config.check_source(ip("127.0.0.1")).is_ok());
        assert!(config.check_source(ip(&quad([10, 1, 2, 3]))).is_ok());
        assert!(config.check_source(ip("198.51.100.9")).is_err());
    }

    #[test]
    fn empty_list_blocks() {
        let config = NetworkConfig {
            ip_allowlist_enabled: true,
            allowed_cidrs: vec![],
            ..NetworkConfig::default()
        };
        assert!(config.check_source(ip("127.0.0.1")).is_ok());
        assert!(config.check_source(ip("192.168.1.9")).is_err());
    }

    #[test]
    fn list_off_allows_all() {
        let config = NetworkConfig::default();
        assert!(config.check_source(ip("198.51.100.9")).is_ok());
    }

    #[test]
    fn bind_fallback() {
        let config = NetworkConfig::default();
        assert_eq!(config.effective_bind("127.0.0.1"), vec!["127.0.0.1".to_string()]);
        let config = NetworkConfig {
            bind_addresses: vec!["127.0.0.1".into(), "127.0.0.1".into(), "".into()],
            ..NetworkConfig::default()
        };
        assert_eq!(config.effective_bind("0.0.0.0"), vec!["127.0.0.1".to_string()]);
    }

    #[test]
    fn preset_parse() {
        assert_eq!(ExposurePreset::parse("localhost").unwrap(), ExposurePreset::Localhost);
        assert_eq!(ExposurePreset::parse("EasyTier").unwrap(), ExposurePreset::Easytier);
        assert!(ExposurePreset::parse("nonsense").is_err());
    }
}
