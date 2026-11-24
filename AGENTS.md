# AGENTS.md — MCP Prism 开发约定

> 本文件是 **MCP Prism**（Rust 单二进制 MCP 网关）的 agent 协作约定。
> 任何 agent 进入本仓库前先读本文件；运维/部署视角另读 `README.md` 与 `docs/CONFIGURATION.md`。

---

## 1. 项目性质

- **Rust 单二进制**（`target/release/mcp-prism`），无 Node/Python 常驻侧车。
- 角色：把多个 **stdio MCP 子进程** 与 **远程 HTTP MCP 端点** 聚合为一个 MCP 服务，对外暴露 `127.0.0.1:8787`（MCP + REST）与 `127.0.0.1:10950`（管理面板）。
- 两种工具面（务必区分，详见 `docs/CONFIGURATION.md`）：
  - **按 provider**：`/mcp/{provider_id}` → 工具名**保留原名**（供 openclaw / Claude Code 等按 `server → tool` 寻址的客户端）
  - **聚合**：`/mcp` → 工具名为 `{provider}__{tool}`（供支持懒加载的客户端，一次拿全量）

## 2. 架构分层（改动前先定位归属层）

| 层 | 目录 | 职责 |
|---|---|---|
| 协议/传输 | `src/server.rs`、`src/mcp.rs` | HTTP/JSON-RPC、路由、tools/list 与 tools/call 分发 |
| 适配层 | `src/adapters/` | 各 provider 适配；`stdio.rs`（子进程聚合）、`remote_mcp.rs`（远程透传）、`stdio_search.rs`（搜索型接入） |
| 配置 | `src/config.rs` | 全部配置从 env/`.env` 装载；`stdio_providers.json` 单独加载 |
| 路由/服务 | `src/service.rs`、`src/router.rs` | 搜索编排、缓存、限流、指标 |
| 前端 | `frontend/` | 管理面板 SPA（构建后 embed 进二进制） |

**Layer-scoped debugging**：先判 bug 属于哪一层，禁止跨层兜底修补。

## 3. 硬约束

- **API-First**：后端能力先定 API 形状（REST 或 MCP 工具），前端只消费，业务逻辑不放前端。
- **凭据只进 `.env`**：`config/prism/` 与 `.env*` 均已 gitignore；**禁止**把密钥写进源码、文档、测试或用例。
- **工具面保真**：透传工具必须原样保留 `description` 与 `inputSchema`（仅可加 `[标题]` 前缀），否则下游 agent 会误用。
- **单二进制**：不引入运行时依赖文件（前端产物 `embed`）。

## 4. 提交前检查

```bash
export PATH="$HOME/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH"
cargo test -j2          # 全部单测须通过
cargo build --release -j2
```

> 低配机器请限制 `-j2`，避免编译期打满内存。

## 5. 参考资源触发表（按需读取，不常驻）

| 任务触发 | 必须读取的参考 |
|---|---|
| 部署、系统服务、端口与反向代理 | `README.md`「部署」章节 |
| 配置项含义、provider 写法、代理与超时 | `docs/CONFIGURATION.md` |
| 服务部署与 systemd 自启 | `README.md`「部署」章节、`docs/DEPLOYMENT.md` |
| 环境搭建、依赖、代理或语言选择 | `agent-reference/environment.md` |
| 图谱工具使用、CLI 不可用、构建故障 | `agent-reference/tooling.md` |
| 视觉/图表/配色风格 | `agent-reference/visualization.md` |
| 开发偏好画像 | `agent-reference/preferences.md` |
