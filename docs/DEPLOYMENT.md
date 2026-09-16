# MCP Prism 部署指南

> 最后更新: 2026-09-16 | 范围: MVP + 管理面板（Admin Console）

## 1. 前提

- Rust 1.92+
- 可访问公网的 Linux 主机或本地开发环境
- 至少一组可用 provider 凭据，或只用无需 key 的 OpenAlex / PubMed

## 2. 环境变量

最小可运行配置：

```bash
cp .env.example .env
```

建议至少设置：

```bash
MCP_PRISM_HMAC_SECRET=replace-me
MCP_PRISM_ENCRYPTION_KEY=replace-me
BRAVE_API_KEY=...
TAVILY_API_KEY=...
```

如果你没有这些 key，也可以先只依赖公开 provider：

```bash
OPENALEX_EMAIL=you@example.com
```

服务不会因为其他 provider 缺失而启动失败。

## 3. 代理策略

MCP Prism 明确支持三种网络模式。

### 模式 A: 继承当前系统代理

适合本地开发环境已经有 `http_proxy` / `https_proxy` / `all_proxy` 的情况。

```bash
MCP_PRISM_PROXY_MODE=system
```

### 模式 B: 完全直连

适合部署在境外 VPS 或无需代理的内网出口。

```bash
MCP_PRISM_PROXY_MODE=direct
```

### 模式 C: 服务级自定义代理

适合服务运行环境本身没有代理变量，但你希望只让 Prism 走代理。

```bash
MCP_PRISM_PROXY_MODE=custom
MCP_PRISM_HTTP_PROXY=http://127.0.0.1:52380
MCP_PRISM_HTTPS_PROXY=http://127.0.0.1:52380
MCP_PRISM_ALL_PROXY=socks5://127.0.0.1:1080
MCP_PRISM_NO_PROXY=127.0.0.1,localhost,.internal
```

`custom` 模式下，服务内部会自己处理 `no_proxy` 旁路。

## 4. 运行

```bash
cargo run -- serve
```

默认监听：

- `http://127.0.0.1:8787`

检查服务：

```bash
curl http://127.0.0.1:8787/health
curl http://127.0.0.1:8787/api/v1/providers
curl http://127.0.0.1:8787/metrics
```

## 5. 签发客户端 key

```bash
curl -X POST http://127.0.0.1:8787/api/v1/admin/wrapped-keys \
  -H 'content-type: application/json' \
  -d '{"client_id":"cursor-prod","ttl_seconds":86400}'
```

如果启用了 `MCP_PRISM_REQUIRE_CLIENT_KEY=true`，后续搜索请求需要带上：

```bash
Authorization: Bearer <wrapped-key>
```

## 6. 调用搜索 API

```bash
curl -X POST http://127.0.0.1:8787/api/v1/search \
  -H 'content-type: application/json' \
  -d '{
    "query": "Rust async runtime comparison",
    "search_type": "web",
    "options": { "limit": 5 }
  }'
```

## 7. 调用 MCP JSON-RPC

```bash
curl -X POST http://127.0.0.1:8787/mcp \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

## 8. MCP 传输选项

- HTTP JSON-RPC:
  - `POST /mcp`
- WebSocket:
  - `GET /mcp/ws`
- SSE:
  - `GET /mcp/sse`
  - 服务会下发一个 `/mcp/message/{session_id}` 供后续 POST
- stdio:

```bash
cargo run -- stdio
```

## 9. 热重载配置

当你更新 `.env` 或 `.env.local` 后，可以重载：

```bash
curl -X POST http://127.0.0.1:8787/api/v1/admin/config/reload
```

## 10. 缓存与 key 管理

缓存预热：

```bash
curl -X POST http://127.0.0.1:8787/api/v1/admin/cache/prewarm \
  -H 'content-type: application/json' \
  -d '{"requests":[{"query":"Rust async runtime","search_type":"web","options":{"limit":3}}]}'
```

撤销 wrapped key：

```bash
curl -X POST http://127.0.0.1:8787/api/v1/admin/wrapped-keys/revoke \
  -H 'content-type: application/json' \
  -d '{"token":"<wrapped-key>"}'
```

## 11. 管理面板（Admin Console）

`mcp-prism serve` 自带内网管理面板（单二进制，前端产物编译期 embed）：同进程监听 `MCP_PRISM_PORT`（默认 8787，MCP/API）与 `MCP_PRISM_ADMIN_PORT`（默认 10950，面板）。两个端口共享同一运行时——面板打开即「看得见状态、点得动操作」：

- 打开 `http://127.0.0.1:10950`：总览 / Provider / stdio 工具 / 工具全览 / Key 管理 / 缓存 / 配置 / 指标 共 8 个视图；
- 面板端口同时代理 `/api`、`/mcp`、`/metrics`（同源直调，无需 CORS）；`MCP_PRISM_ADMIN_PORT=0` 可关闭面板监听；
- 开启 `MCP_PRISM_REQUIRE_CLIENT_KEY=true` 后，面板内所有 `/api/*` 与 curl 一致要求 Bearer 令牌（在侧栏底部填入已签发 key 即可）。

### 面板构建（从源码出单二进制）

前端产物在编译期嵌入（rust-embed），因此**先构建前端、再编译 Rust**：

```bash
# 1) 前端：Node 20+ 与 pnpm
cd frontend && pnpm install && pnpm build   # 产出 frontend/dist/
cd ..

# 2) Rust：cargo 自动嵌入 dist（缺失时 build.rs 生成占位页，编译不失败）
cargo build --release
```

产物即 `target/release/mcp-prism`，无需拷贝任何静态文件。

> 若不构建前端直接 `cargo build`，面板显示「前端尚未构建」占位页并给出构建命令，MCP/API 服务不受影响。

### 面板回滚

- 仅回退前端：删除/还原 `frontend/dist` 后重编二进制即可（面板回落占位页）；
- 整体回退：`git revert` 引入面板的提交（前端目录与 admin 端点均独立新增，既有 17 个 route 语义零变更）。

### 安全边界

面板默认绑定 `MCP_PRISM_HOST`（默认 127.0.0.1）。**公网暴露面板前必须自行加鉴权/反代防护**：admin 只读端点不携带独立鉴权体系，仅与 `require_client_key` 的既有 Bearer 机制对齐。

## 12. 容器部署

```bash
docker compose up --build
```

容器镜像为多阶段构建：`node:22`（前端）→ `rust:1.98`（cargo，编译期 embed 前端产物）→ `bookworm-slim`（runner）。

相关文件：

- `Dockerfile`
- `docker-compose.yml`
- `nginx/nginx.conf`
- `prometheus/prometheus.yml`
- `prometheus/alerts.yml`

## 13. Checkfix

部署前至少执行：

```bash
cargo fmt --check
cargo check
cargo test
cd frontend && pnpm lint && pnpm build
```

## 14. 故障排查

- provider 全部不可用：
  - 检查 `/api/v1/providers`
  - 检查对应 key 是否存在
  - 检查代理模式是否正确
- 路由模型不可用：
  - 检查 `MCP_PRISM_ROUTER_ENABLE_LLM`
  - 检查 `MCP_PRISM_ROUTER_BASE_URL` / `MCP_PRISM_ROUTER_API_KEY`
  - 即使失败，也应自动退回 heuristic line
- 远端 VPS 不走代理：
  - 设置 `MCP_PRISM_PROXY_MODE=direct`
