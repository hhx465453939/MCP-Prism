//! 稳定 MCP 栈的容器化导出与迁移打包 CLI（CHG-20261204 M14）。
//!
//! 只读写文件，不启停任何服务；容器化是**显式可选**能力。

use std::path::PathBuf;

use clap::Subcommand;

use crate::{
    config::AppConfig,
    error::{AppError, AppResult},
    stack,
};

#[derive(Subcommand)]
pub enum StackCommand {
    /// 扫描当前栈（部署形态 / 宿主机路径 / 容器路径 / 是否含密钥）
    Inspect {
        /// JSON 输出
        #[arg(long)]
        json: bool,
    },
    /// 生成容器化工程（Dockerfile + compose + 容器版配置 + .env 模板）
    ExportDocker {
        #[arg(long)]
        out: PathBuf,
        /// 追加浏览器层（含 scrapling 等浏览器 MCP 时用）
        #[arg(long)]
        with_browser: bool,
    },
    /// 生成迁移包目录（manifest + SHA256 + restore.sh）
    Backup {
        #[arg(long)]
        out: PathBuf,
        /// 附带真实凭据（默认脱敏：密钥置空）
        #[arg(long)]
        include_secrets: bool,
    },
}

pub fn run(command: StackCommand) -> AppResult<()> {
    let config = AppConfig::load()?;
    let providers = config.stdio_providers.clone();
    let remotes = config.providers.remote_mcp.clone();

    match command {
        StackCommand::Inspect { json } => {
            let entries = stack::inspect(&providers);
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
                return Ok(());
            }
            println!(
                "{:<18} {:<14} {:<8} {:<6} CONTAINER PATH",
                "ID", "KIND", "ENABLED", "SECRET"
            );
            for entry in &entries {
                println!(
                    "{:<18} {:<14} {:<8} {:<6} {}",
                    entry.id,
                    entry.deploy_kind,
                    if entry.enabled { "yes" } else { "no" },
                    if entry.has_secret_env { "yes" } else { "-" },
                    entry
                        .container_paths
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "-".to_string())
                );
            }
            println!();
            println!("total: {} provider(s)", entries.len());
            Ok(())
        }
        StackCommand::ExportDocker { out, with_browser } => {
            let written = stack::export_docker(&out, &providers, &remotes, with_browser)?;
            println!("exported {} file(s) into {}", written.len(), out.display());
            for path in written {
                println!("  {path}");
            }
            println!();
            println!("next: see README.md in that directory (source/venv copying is manual on purpose)");
            Ok(())
        }
        StackCommand::Backup {
            out,
            include_secrets,
        } => {
            if include_secrets {
                eprintln!("WARNING: bundle will contain real credentials; keep it private (0600)");
            }
            let manifest = stack::export_backup(&out, &providers, &remotes, include_secrets)?;
            println!("manifest: {} file(s)", manifest.file_count);
            if !include_secrets {
                let hits = stack::scan_plaintext_secrets(&out);
                if hits.is_empty() {
                    println!("desensitized scan: 0 plaintext secret(s) found");
                } else {
                    return Err(AppError::Validation(format!(
                        "desensitized bundle still contains secrets at: {}",
                        hits.join(", ")
                    )));
                }
            }
            println!("bundle dir: {}", out.display());
            println!("verify: bash {}/restore.sh --dry-run", out.display());
            Ok(())
        }
    }
}
