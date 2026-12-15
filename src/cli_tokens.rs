//! 令牌管理 CLI（CHG-20261204 M10）。
//!
//! 与 Web 面板 **1:1 镜像**：面板里能点的每一个令牌动作，这里都有对应命令，
//! 用于 SSH 急救与脚本化（尤其是把自己锁在面板外面时的 `reset-admin`）。
//!
//! 设计要点：
//! - 直接读写 `config/prism/tokens.json`（`0600`，temp+rename 原子替换），
//!   **不依赖服务在跑**；
//! - 运行中的 `serve` 通过 mtime 轮询感知文件变化（`TokenStore::refresh_from_disk`），
//!   所以 CLI 改完**不需要重启服务**，三虾一鸭连接不断；
//! - 明文只在 `create` / `rotate` / `reset-admin` 输出一次，`list` 默认掩码。

use clap::Subcommand;

use crate::{
    error::{AppError, AppResult},
    tokens::{ExposureMode, TokenKind, TokenProfile, TokenProfilePatch, TokenStore},
};

#[derive(Subcommand)]
pub enum TokenCommand {
    /// 生成一枚 admin 令牌（若已存在有效 admin 则拒绝，不覆盖）
    InitAdmin {
        #[arg(long, default_value = "web-admin")]
        label: String,
    },
    /// 急救：强制生成一枚新 admin 令牌，可选择性撤销旧的 admin（**绝不动 client 令牌**）
    ResetAdmin {
        #[arg(long, default_value = "emergency-admin")]
        label: String,
        /// 同时撤销所有旧 admin 令牌（默认保留，便于回退）
        #[arg(long)]
        revoke_old: bool,
    },
    /// 新建令牌
    Create {
        #[arg(long, value_parser = ["client", "admin"])]
        kind: String,
        #[arg(long)]
        label: String,
        /// 暴露模式：smart（4 元工具+置顶热工具）/ scoped（精选 provider 直出）/ full（全量，向后兼容）
        #[arg(long, default_value = "full", value_parser = ["smart", "scoped", "full"])]
        mode: String,
        /// 允许的 provider id（逗号分隔；仅 smart/scoped 或需限制 full 时提供；不传=不限制）
        #[arg(long)]
        providers: Option<String>,
        /// smart 模式置顶热工具（完整工具名，逗号分隔）
        #[arg(long)]
        pin: Option<String>,
        /// smart 模式置顶工具数量上限
        #[arg(long, default_value_t = 15)]
        max_direct_tools: usize,
        /// 每令牌每分钟调用上限（仅 tools/call）
        #[arg(long)]
        rate_limit_rpm: Option<u32>,
    },
    /// 更新令牌暴露配置（label / mode / providers / pin / 限流）
    Update {
        id: String,
        #[arg(long, value_parser = ["smart", "scoped", "full"])]
        mode: Option<String>,
        /// 逗号分隔 provider id；传 `none` 清空为不限制
        #[arg(long)]
        providers: Option<String>,
        /// 逗号分隔 pinned 工具名；传 `none` 清空
        #[arg(long)]
        pin: Option<String>,
        #[arg(long)]
        max_direct_tools: Option<usize>,
        #[arg(long)]
        rate_limit_rpm: Option<u32>,
        /// 清空 rate limit
        #[arg(long)]
        clear_rate_limit: bool,
    },
    /// 列出令牌（默认掩码）
    List {
        /// 显示明文（仅本机终端，勿在共享屏幕/日志中使用）
        #[arg(long)]
        reveal: bool,
        /// 包含已撤销的
        #[arg(long)]
        show_revoked: bool,
    },
    /// 轮换指定令牌（默认旧令牌立即失效）
    Rotate {
        id: String,
        /// 宽限期秒数：>0 时新旧令牌同时有效，用于平滑过渡
        #[arg(long, default_value_t = 0)]
        grace_seconds: u64,
    },
    /// 撤销指定令牌
    Revoke { id: String },
    /// 打印令牌库路径
    Path,
}

pub fn run(command: TokenCommand) -> AppResult<()> {
    let store = TokenStore::load(token_file())?;

    match command {
        TokenCommand::Path => {
            println!("{}", store.path().display());
            Ok(())
        }
        TokenCommand::InitAdmin { label } => {
            match store.bootstrap_admin(&label)? {
                Some(plaintext) => {
                    println!("created admin token (label: {label})");
                    println!("{plaintext}");
                    println!();
                    println!("store: {} (mode 0600)", store.path().display());
                    Ok(())
                }
                None => Err(AppError::Validation(
                    "an admin token already exists; use `token reset-admin` to issue a new one"
                        .to_string(),
                )),
            }
        }
        TokenCommand::ResetAdmin { label, revoke_old } => {
            // 急救路径：即便已有 admin 也强制发新的。
            let (view, plaintext) = store.issue(label.clone(), TokenKind::Admin)?;
            println!("created admin token id={} (label: {label})", view.id);
            println!("{plaintext}");

            if revoke_old {
                let rows = store.list()?;
                let mut revoked = 0usize;
                for row in rows {
                    if row.kind != "admin" || row.id == view.id || row.revoked {
                        continue;
                    }
                    store.revoke(&row.id)?;
                    revoked += 1;
                }
                println!("revoked {revoked} previous admin token(s)");
            } else {
                println!("previous admin tokens kept; pass --revoke-old to revoke them");
            }
            println!("note: client tokens are untouched");
            Ok(())
        }
        TokenCommand::Create {
            kind,
            label,
            mode,
            providers,
            pin,
            max_direct_tools,
            rate_limit_rpm,
        } => {
            let kind = TokenKind::parse(&kind)?;
            let profile = TokenProfile {
                exposure_mode: ExposureMode::parse(&mode)?,
                allowed_providers: providers.as_deref().map(parse_list),
                pinned_tools: pin.as_deref().map(parse_list).unwrap_or_default(),
                max_direct_tools,
                rate_limit_rpm,
            };
            let (view, plaintext) = store.issue_with_profile(label.clone(), kind, profile)?;
            println!(
                "created {} token id={} (label: {label}, mode: {})",
                view.kind,
                view.id,
                view.profile.exposure_mode.as_str()
            );
            println!("{plaintext}");
            Ok(())
        }
        TokenCommand::Update {
            id,
            mode,
            providers,
            pin,
            max_direct_tools,
            rate_limit_rpm,
            clear_rate_limit,
        } => {
            let patch = TokenProfilePatch {
                label: None,
                exposure_mode: mode
                    .as_deref()
                    .map(ExposureMode::parse)
                    .transpose()?,
                allowed_providers: providers.as_deref().map(|raw| {
                    if raw.trim().eq_ignore_ascii_case("none") || raw.trim().is_empty() {
                        None
                    } else {
                        Some(parse_list(raw))
                    }
                }),
                pinned_tools: pin.as_deref().map(|raw| {
                    if raw.trim().eq_ignore_ascii_case("none") {
                        Vec::new()
                    } else {
                        parse_list(raw)
                    }
                }),
                max_direct_tools,
                rate_limit_rpm: if clear_rate_limit {
                    Some(None)
                } else {
                    rate_limit_rpm.map(Some)
                },
            };
            let view = store.update_profile(&id, &patch)?;
            println!(
                "updated token id={} label={} mode={} providers={:?} pinned={:?} max_direct_tools={} rate_limit_rpm={:?}",
                view.id,
                view.label,
                view.profile.exposure_mode.as_str(),
                view.profile.allowed_providers,
                view.profile.pinned_tools,
                view.profile.max_direct_tools,
                view.profile.rate_limit_rpm
            );
            Ok(())
        }
        TokenCommand::List {
            reveal,
            show_revoked,
        } => {
            let rows = store.list()?;
            if rows.is_empty() {
                println!("(no tokens)");
                return Ok(());
            }
            println!(
                "{:<16} {:<16} {:<7} {:<7} {:<10} {:<21} TOKEN",
                "ID", "LABEL", "KIND", "MODE", "STATE", "CREATED"
            );
            for row in rows {
                if row.revoked && !show_revoked {
                    continue;
                }
                let state = if row.revoked { "revoked" } else { "active" };
                // `--reveal` 才取明文（掩码里没有原文），默认永远只显示掩码
                let shown = if reveal {
                    plaintext_for(&store, &row.id).unwrap_or_else(|| row.token_masked.clone())
                } else {
                    row.token_masked.clone()
                };
                println!(
                    "{:<16} {:<16} {:<7} {:<7} {:<10} {:<21} {}",
                    row.id,
                    row.label,
                    row.kind,
                    row.profile.exposure_mode.as_str(),
                    state,
                    row.created_at,
                    shown
                );
            }
            Ok(())
        }
        TokenCommand::Rotate { id, grace_seconds } => {
            let (view, plaintext) = store.rotate_with_grace(&id, grace_seconds)?;
            println!("rotated -> new id={} (label: {})", view.id, view.label);
            println!("{plaintext}");
            if grace_seconds > 0 {
                println!("old token stays valid for {grace_seconds}s (grace period)");
            }
            Ok(())
        }
        TokenCommand::Revoke { id } => {
            // 自锁保护：CLI 也不许把最后一枚 admin 干掉
            let rows = store.list()?;
            let target = rows
                .iter()
                .find(|row| row.id == id)
                .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
            if target.kind == "admin" && !target.revoked && store.active_admin_count()? <= 1 {
                return Err(AppError::Validation(
                    "refusing to revoke the last active admin token; run `token reset-admin` first"
                        .to_string(),
                ));
            }
            store.revoke(&id)?;
            println!("revoked {id}");
            Ok(())
        }
    }
}

fn parse_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// 令牌库路径（与 serve 共用同一套 env 解析）。
fn token_file() -> String {
    std::env::var("MCP_PRISM_TOKENS_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "config/prism/tokens.json".to_string())
}

/// 取明文（仅 `list --reveal` 用；读一次文件，不经网络）。
fn plaintext_for(store: &TokenStore, id: &str) -> Option<String> {
    let raw = std::fs::read_to_string(store.path()).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
    parsed
        .get("tokens")?
        .as_array()?
        .iter()
        .find(|row| row.get("id").and_then(|value| value.as_str()) == Some(id))?
        .get("token")?
        .as_str()
        .map(|value| value.to_string())
}
