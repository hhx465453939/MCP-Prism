//! 网关暴露面 CLI（CHG-20261204 M11）。
//!
//! 面板被自己锁在外面时的**唯一急救入口**：SSH 一条命令改监听地址。
//! 直接改 `config/prism/network.json` 并重启服务生效（监听地址变更必须重绑端口）。

use clap::Subcommand;

use crate::{
    error::{AppError, AppResult},
    network::{self, ExposurePreset, NetworkConfig},
};

#[derive(Subcommand)]
pub enum NetworkCommand {
    /// 显示当前暴露面配置与推导出的监听地址
    Show,
    /// 设置暴露面（写盘；重启服务后生效）
    Set {
        /// localhost | lan | easytier | tailscale | all | custom
        #[arg(long)]
        preset: Option<String>,
        /// 显式指定 MCP 监听地址（可重复；隐含 custom）
        #[arg(long = "bind")]
        bind: Vec<String>,
        /// 显式指定面板监听地址（可重复）
        #[arg(long = "admin-bind")]
        admin_bind: Vec<String>,
        /// 开启来源白名单
        #[arg(long)]
        allowlist: bool,
        /// 关闭来源白名单
        #[arg(long)]
        no_allowlist: bool,
        /// 追加 CIDR/单 IP 到白名单（可重复）
        #[arg(long = "allow-cidr")]
        allow_cidr: Vec<String>,
        /// 清空白名单
        #[arg(long)]
        clear_allowlist: bool,
    },
    /// 打印配置文件路径
    Path,
}

pub fn run(command: NetworkCommand) -> AppResult<()> {
    let env_host = std::env::var("MCP_PRISM_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut config = NetworkConfig::load_or_init(&env_host);

    match command {
        NetworkCommand::Path => {
            println!("{}", network::network_config_path().display());
            Ok(())
        }
        NetworkCommand::Show => {
            println!("config : {}", network::network_config_path().display());
            println!("preset : {}", config.preset.as_str());
            println!("mcp    : {:?}", config.effective_bind(&env_host));
            println!("admin  : {:?}", config.effective_admin_bind(&env_host));
            println!(
                "allowlist: {} {:?}",
                if config.ip_allowlist_enabled { "on" } else { "off" },
                config.allowed_cidrs
            );
            println!("localhost always allowed: {}", config.allow_localhost_always);
            Ok(())
        }
        NetworkCommand::Set {
            preset,
            bind,
            admin_bind,
            allowlist,
            no_allowlist,
            allow_cidr,
            clear_allowlist,
        } => {
            if let Some(preset) = preset.as_deref() {
                let parsed = ExposurePreset::parse(preset)?;
                config.preset = parsed;
                config.bind_addresses = network::addresses_for_preset(parsed);
                config.admin_bind_addresses = config.bind_addresses.clone();
            }
            if !bind.is_empty() {
                config.bind_addresses = bind;
                config.preset = ExposurePreset::Custom;
            }
            if !admin_bind.is_empty() {
                config.admin_bind_addresses = admin_bind;
            }
            if allowlist {
                config.ip_allowlist_enabled = true;
            }
            if no_allowlist {
                config.ip_allowlist_enabled = false;
            }
            if clear_allowlist {
                config.allowed_cidrs.clear();
            }
            for entry in allow_cidr {
                if !config.allowed_cidrs.contains(&entry) {
                    config.allowed_cidrs.push(entry);
                }
            }

            // 防呆：不允许把 127.0.0.1 去掉（会切断本机容器）
            let effective = config.effective_bind(&env_host);
            // `0.0.0.0` 已包含回环，不算「去掉回环」
            let covers_loopback = effective
                .iter()
                .any(|addr| addr == "127.0.0.1" || addr == "0.0.0.0" || addr == "::");
            if !covers_loopback {
                return Err(AppError::Validation(
                    "refusing to write a config without 127.0.0.1 in bind addresses \
                     (local MCP clients would be cut off). Pass --bind 127.0.0.1 explicitly if you really mean it."
                        .to_string(),
                ));
            }
            // CIDR 语法校验
            for entry in &config.allowed_cidrs {
                let base = entry.split('/').next().unwrap_or(entry);
                if base.parse::<std::net::IpAddr>().is_err() {
                    return Err(AppError::Validation(format!("invalid CIDR entry: {entry}")));
                }
            }

            config.persist()?;
            println!("written: {}", network::network_config_path().display());
            println!("preset : {}", config.preset.as_str());
            println!("mcp    : {:?}", config.effective_bind(&env_host));
            println!("admin  : {:?}", config.effective_admin_bind(&env_host));
            println!();
            println!("restart to apply: systemctl --user restart mcp-prism");
            Ok(())
        }
    }
}
