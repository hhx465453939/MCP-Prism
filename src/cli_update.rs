//! `mcp-prism update` 子命令（CHG-20261215 M4 / ADR-6）。
//!
//! 与 [`crate::update`] 的分工：这里只做参数解析与人类可读输出；下载、校验、
//! 原子替换、回滚和重启策略都在 `update.rs`。
//!
//! 接线方式（扁平 flag，供 `main.rs`）：
//!
//! ```ignore
//! Command::Update { check, apply, rollback, mirror, force } => {
//!     cli_update::run_update_command(check, apply, rollback, mirror, force).await
//! }
//! ```

use clap::Subcommand;

use crate::{
    error::{AppError, AppResult},
    update::{
        RestartMode, UpdateApplyResult, UpdateOptions, apply_update, asset_download_url,
        asset_name, check_release, rollback_update,
    },
};

/// 子命令形式（可选；`main.rs` 也可用下方扁平 flag 函数）。
#[derive(Debug, Clone, Subcommand)]
pub enum UpdateCommand {
    /// 检查是否有新版本（默认动作）
    Check,
    /// 下载、校验 SHA-256、原子替换并按需重启
    Apply {
        /// 追加一个优先使用的 GitHub 镜像前缀（如 https://ghfast.top）
        #[arg(long)]
        mirror: Option<String>,
        /// 即使已是最新版本也强制重新安装
        #[arg(long)]
        force: bool,
    },
    /// 恢复上一次更新前的二进制（`<bin>.prev`）
    Rollback,
}

/// 子命令入口（async；在 tokio 运行时内 `.await`）。
pub async fn run(command: UpdateCommand) -> AppResult<()> {
    match command {
        UpdateCommand::Check => {
            run_update_command(true, false, false, None, false).await
        }
        UpdateCommand::Apply { mirror, force } => {
            run_update_command(false, true, false, mirror, force).await
        }
        UpdateCommand::Rollback => {
            run_update_command(false, false, true, None, false).await
        }
    }
}

/// 扁平 flag 入口：`mcp-prism update [--check | --apply | --rollback] [--mirror <url>] [--force]`。
///
/// - 无动作 flag 时默认 `--check`；同时给多个动作返回校验错误。
/// - `--mirror` 会优先于环境/默认镜像，并保留原有镜像作为后续回退。
/// - 这是 **async** 函数：`main` 里请 `.await`（`#[tokio::main]` 环境）。
/// - `--apply` / `--rollback` 使用同步 `systemctl --user try-restart` 重启策略；
///   未检测到 `systemd --user` 时只打印手工重启提示，不会杀掉自己。
pub async fn run_update_command(
    check: bool,
    apply: bool,
    rollback: bool,
    mirror: Option<String>,
    force: bool,
) -> AppResult<()> {
    let selected = [check, apply, rollback]
        .into_iter()
        .filter(|flag| *flag)
        .count();
    if selected > 1 {
        return Err(AppError::Validation(
            "update: choose only one of --check, --apply, --rollback".to_string(),
        ));
    }
    let options = build_options(mirror)?;
    if apply {
        run_apply(&options, force).await
    } else if rollback {
        run_rollback(&options).await
    } else {
        run_check(&options).await
    }
}

fn build_options(mirror: Option<String>) -> AppResult<UpdateOptions> {
    let mut options = UpdateOptions::from_env();
    // CLI 进程可以同步等 systemctl 完成；Web API 用 Deferred。
    options.restart_mode = RestartMode::Blocking;
    if let Some(mirror) = mirror {
        let mirror = mirror.trim();
        if mirror.is_empty() {
            return Err(AppError::Validation(
                "update: --mirror must not be empty".to_string(),
            ));
        }
        let mut mirrors = vec![mirror.to_string()];
        for existing in &options.mirrors {
            if existing != mirror && !mirrors.contains(existing) {
                mirrors.push(existing.clone());
            }
        }
        options.mirrors = mirrors;
    }
    Ok(options)
}

async fn run_check(options: &UpdateOptions) -> AppResult<()> {
    if options.disabled {
        println!("update checks are disabled (MCP_PRISM_UPDATE_DISABLED=true)");
        return Ok(());
    }
    let release = check_release(options).await?;
    let status = &release.status;
    println!("current version:  {}", status.current_version);
    println!(
        "latest version:   {}",
        status.latest_version.as_deref().unwrap_or("unknown")
    );
    println!(
        "update available: {}",
        if status.update_available { "yes" } else { "no" }
    );
    println!("target:           {}", release.target);
    let asset = release.asset_name.clone().unwrap_or_else(|| {
        status
            .latest_version
            .as_deref()
            .map(|version| asset_name(version, &release.target))
            .unwrap_or_else(|| "unknown".to_string())
    });
    println!("asset:            {asset}");
    let download = release.download_url.clone().unwrap_or_else(|| {
        let version = status.latest_version.as_deref().unwrap_or("0.0.0");
        asset_download_url(version, &release.target)
    });
    println!("download:         {download}");
    match &release.sha256 {
        Some(sha256) => println!("sha256:           {sha256}"),
        None => println!(
            "sha256:           (missing in release assets; --apply will refuse to install)"
        ),
    }
    if let Some(url) = &status.release_url {
        println!("release:          {url}");
    }
    if let Some(notes) = &status.release_notes {
        println!("notes:");
        for line in notes.lines() {
            println!("  {line}");
        }
    }
    if let Some(error) = &status.last_error {
        println!("last error:       {error}");
    }
    Ok(())
}

async fn run_apply(options: &UpdateOptions, force: bool) -> AppResult<()> {
    let result = apply_update(options, force).await?;
    print_result("update", &result);
    Ok(())
}

async fn run_rollback(options: &UpdateOptions) -> AppResult<()> {
    let result = rollback_update(options).await?;
    print_result("rollback", &result);
    Ok(())
}

fn print_result(action: &str, result: &UpdateApplyResult) {
    if result.ok {
        println!("{action}: {} -> {}", result.from, result.to);
    } else {
        println!("{action}: no changes ({} -> {})", result.from, result.to);
    }
    println!("{}", result.message);
    if result.restarting {
        println!("restart: requested");
    }
}
