use clap::{Parser, Subcommand};
use mcp_prism::{AppConfig, cli_connect, cli_doctor, cli_fleet::{self, FleetCommand}, cli_stack::{self, StackCommand}, cli_network::{self, NetworkCommand}, cli_tokens::{self, TokenCommand}, cli_update, error::AppResult, server};
use tracing_subscriber::{EnvFilter, fmt};

#[derive(Parser)]
#[command(name = "mcp-prism")]
#[command(about = "Rust MCP aggregation pool with proxy-aware routing.")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    Serve,
    Stdio,
    PrintConfig,
    /// 令牌管理（与 Web 面板 1:1 镜像；不需要服务在跑）
    Token {
        #[command(subcommand)]
        command: TokenCommand,
    },
    /// 网关暴露面（监听地址 / 来源白名单）；被锁在外面时的急救入口
    Network {
        #[command(subcommand)]
        command: NetworkCommand,
    },
    /// 舰队配置联动（预览 / 同步各消费方的 mcporter.json）
    Fleet {
        #[command(subcommand)]
        command: FleetCommand,
    },
    /// 稳定 MCP 栈的容器化导出与迁移打包（显式可选，不动运行态）
    Stack {
        #[command(subcommand)]
        command: StackCommand,
    },
    /// 体检：监听端口、/health、provider 就绪度与防火墙可达性提示
    Doctor {
        /// JSON 输出（供脚本/面板消费）
        #[arg(long)]
        json: bool,
    },
    /// 生成极简 MCP 接入片段（1 URL + 1 API Key；OpenClaw/Claude Code/Cursor/Codex/Cherry Studio/Antigravity）
    Connect {
        /// 客户端：all / openclaw / openclaw-mcporter / openclaw-json / claude-code / cursor / codex / cherry-studio / antigravity
        #[arg(default_value = "all")]
        client: String,
        /// 指定令牌 id（缺省用第一枚有效 client 令牌）
        #[arg(long)]
        token_id: Option<String>,
        /// 对外主机名/IP（缺省 127.0.0.1；可传 host 或 host:port）
        #[arg(long)]
        host: Option<String>,
        /// 网关端口（缺省 MCP_PRISM_PORT 或 8787）
        #[arg(long)]
        port: Option<u16>,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// GitHub Release 自更新（检查 / 下载校验替换 / 回滚）
    Update {
        /// 只检查是否有新版本
        #[arg(long)]
        check: bool,
        /// 下载、SHA-256 校验并原子替换二进制（保留 .prev 回滚）
        #[arg(long)]
        apply: bool,
        /// 回滚到 .prev 备份
        #[arg(long)]
        rollback: bool,
        /// 指定 GitHub 镜像（如 https://ghfast.top）
        #[arg(long)]
        mirror: Option<String>,
        /// 强制应用（即使 semver 不更新，用于重装同版本）
        #[arg(long)]
        force: bool,
    },
}

#[tokio::main]
async fn main() -> AppResult<()> {
    let config = AppConfig::load()?;
    init_tracing(config.log_format);

    match Cli::parse().command.unwrap_or(Command::Serve) {
        Command::Serve => server::serve(config).await,
        Command::Stdio => server::run_stdio(config).await,
        Command::Token { command } => cli_tokens::run(command),
        Command::Network { command } => cli_network::run(command),
        Command::Fleet { command } => cli_fleet::run(command),
        Command::Stack { command } => cli_stack::run(command),
        Command::Doctor { json } => cli_doctor::run(json).await,
        Command::Connect {
            client,
            token_id,
            host,
            port,
            json,
        } => cli_connect::run(client, token_id, host, port, json),
        Command::Update {
            check,
            apply,
            rollback,
            mirror,
            force,
        } => cli_update::run_update_command(check, apply, rollback, mirror, force).await,
        Command::PrintConfig => {
            println!(
                "{}",
                serde_json::to_string_pretty(&config.redacted_snapshot())?
            );
            Ok(())
        }
    }
}

fn init_tracing(log_format: mcp_prism::config::LogFormat) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match log_format {
        mcp_prism::config::LogFormat::Json => {
            fmt().with_env_filter(filter).json().init();
        }
        mcp_prism::config::LogFormat::Pretty => {
            fmt().with_env_filter(filter).compact().init();
        }
    }
}
