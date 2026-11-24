# CLAUDE.md — 协作与开发规则

> 本文件面向所有 AI agent 与协作者。项目定位与部署见 `README.md`，配置详解见 `docs/CONFIGURATION.md`。
> 本仓库为开源项目：**文档与代码中不得出现内部代号、真实主机路径、真实服务域名或任何真实凭据**。

---

## 1. 技术栈与交付形态

- **Rust**（edition 见 `Cargo.toml`），产出**单二进制** `target/release/mcp-prism`。
- 管理面板为 Vue3 + Vite SPA，构建产物由 `build.rs` 在编译期嵌入二进制（`rust-embed`）；**未构建前端时使用占位页，不影响 MCP 功能**。
- 不引入 Node/Python 常驻侧车；stdio MCP 子进程按需拉起并保活。

## 2. 核心开发规则

1. **API-First**：任何后端能力先定义清晰的对外形状（REST 端点或 MCP 工具的 `name/description/inputSchema`），再实现；文档与实现同步更新。
2. **分层定位后再改**：先用知识图谱或代码搜索确定问题归属层（协议层 `server.rs` / 适配层 `adapters/` / 配置层 `config.rs` / 前端）。**禁止跨层兜底修补**。
3. **工具面保真**：向客户端暴露上游工具时，必须原样保留 `description` 与 `inputSchema`（仅允许加 `[标题]` 前缀）。破坏保真会让下游 agent 误用工具。
4. **单一配置来源**：全部运行期配置来自 `.env` / 环境变量（详见 `docs/CONFIGURATION.md`）。不新增第二套配置文件格式。
5. **凭据零入库**：`.env*`、`config/prism/`、`tasks/`、`.debug/` 均已 gitignore。**禁止**把密钥写入源码、测试、文档或提交信息。

## 3. 提交前必须通过

```bash
export PATH="$HOME/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH"   # 若使用 rustup 工具链
cargo test -j2          # 全部单测通过
cargo build --release -j2
```

低配机器请保留 `-j2`，避免编译期打满内存。

## 4. 文档写作规范（开源可见）

- 一律使用**中性技术表述**（`MCP 客户端` / `部署实例` / `$PRISM_HOME`），不出现任何内部项目代号或私人部署信息。
- 示例中的密钥、令牌、主机名、绝对路径**必须使用占位符**，如 `<your-hmac-secret>`、`/opt/mcp-prism`。
- 不要写入无法从公开信息推导的内部拓扑、内网地址或运维流水。

## 5. 参考资源触发表（按需读取，不常驻）

| 任务触发 | 必须读取的参考 |
|---|---|
| 部署、系统服务、端口与反向代理 | `README.md`「部署」、`docs/DEPLOYMENT.md` |
| 配置项含义、provider 写法、代理与超时 | `docs/CONFIGURATION.md` |
| 环境搭建、依赖、代理或语言选择 | `agent-reference/environment.md` |
| 图谱工具使用、CLI 不可用、构建故障 | `agent-reference/tooling.md` |
| 视觉/图表/配色风格 | `agent-reference/visualization.md` |
| 开发偏好画像 | `agent-reference/preferences.md` |
