# MCP 灵犀 · MCP Prism

<p align="center">
  <img src="materials/mcp-prism-logo.png" alt="MCP Prism logo — 一束光经棱镜折射为多源信息谱" width="420">
</p>

<p align="center">
  <strong>Rust 构建的 MCP 信息池</strong> — 统一、安全、低上下文占用的智能化外部信息底座<br/>
  <em>与 LLM 协同，构成 Agent 高效执行任务的底层「信息引擎」</em>
</p>

<p align="center">
  <b>中文文档</b> · <a href="README.md">English</a>
</p>

---

## 它在栈里的位置：智能体农场的基础设施

MCP Prism 是**多智能体系统的「工具/数据面」**。它只回答一个问题：
*我的多个智能体共享哪些外部能力，又该如何安全地触达它们？*

当你要同时跑很多智能体（**一个智能体农场**），如果每个都自己接一遍 provider，就会崩：
密钥各存一份、工具列表各拷一遍、限流各算一套、出了事没有统一观测。
解法是架构性的——把控制面拆成两层：

| 层 | 项目 | 职责 |
|---|---|---|
| **模型 / LLM 集成** | [**Magpie**](https://github.com/yetone/magpie) | 模型路由、provider 密钥、配额、降级——LLM 流量的统一网关 |
| **工具 / 数据面** | **MCP Prism**（本仓库） | MCP server 聚合、工具面管理、上游数据凭据、缓存、限流 |

Magpie 管「用哪个模型思考」，MCP Prism 管「它能用哪些工具行动」。
于是每个智能体**不持有任何 provider 凭据、不重复配置工具**——从第 1 个加到第 10 个，边际成本几乎为零。

### 推荐组合（最佳实践）

1. **部署 Magpie** 承载 LLM 流量：模型、密钥、降级只配一处。
2. **部署 MCP Prism** 承载工具/数据流量：上游源与凭据只配一处。
3. **让每个智能体**（Cursor、Claude Code、自研运行时）同时指向两个网关。
4. **横向扩容**：新智能体天然继承完整的模型与工具能力，无需逐个接线。

> 两个网关默认都只绑回环地址。对外暴露请显式处理（反向代理 + 鉴权），
> 并确保上游凭据只存在于服务端。

---

## 痛点：为什么需要它

如果你在用 AI Agent（Cursor / Claude Code / Claude Desktop / 自建运行时），下面这几堵墙大概率撞过：

| 痛点 | 现实场景 | 后果 |
|---|---|---|
| **工具爆炸** | 接 10 个 MCP server 就有 100+ 个工具定义 | 系统提示被工具 schema 吃满，token 成本飙升，模型注意力被稀释 |
| **凭据散落** | 每个 server 一把 key，分别写在各客户端配置文件里 | 任意一份配置泄露或误提交就全盘皆输；轮换要逐处改 |
| **配置漂移** | 多台机器、多个 agent 各配一套 | 新增一个数据源要改 N 处，版本不一致导致行为诡异 |
| **传输协议混杂** | stdio / SSE / streamable-http 各有各的坑 | 换个客户端就踩兼容性，调试成本高 |
| **配额失控** | 多个付费源配额分散 | 单源被打爆（429），其他源却闲着 |
| **缺乏观测** | 出问题只能看客户端日志 | 不知道哪个源慢、哪个超时、哪个在限流 |

**MCP Prism 的思路**：把这些「每个客户端各自解决」的麻烦，收敛成**一台服务端**的统一问题。

| 痛点 | 本项目的做法 |
|---|---|
| 工具爆炸 | 两种工具面：按 provider 拆分（`/mcp/{id}` 只暴露该源工具）与全量聚合（`/mcp`，供支持懒加载的客户端） |
| 凭据散落 | 上游 Key 只存服务端 `.env`；对外只发一把 wrapped key |
| 配置漂移 | 一份 stdio 清单 + 一份远程清单，改一处全局生效 |
| 传输协议混杂 | 对外统一 streamable-http；对内统一适配 stdio 子进程与远程端点 |
| 配额失控 | 按 provider 独立 rpm + 客户端 rpm + 缓存平滑 |
| 缺乏观测 | `/health`、`/metrics`、`/api/v1/admin/*` 与自带管理面板 |

> **设计底线：工具面保真。** 透传上游工具时原样保留 `description` 与 `inputSchema`（仅可加来源前缀），绝不因聚合而让下游 agent 误用工具。

---

## 部署（5 分钟，逐行可执行）

> 下文用 `$PRISM_HOME` 代表安装目录，请按实际路径替换。当前用户需有 sudo 权限（仅首次建用户/目录时需要）。

### 1. 依赖

| 依赖 | 版本要求 | 用途 |
|---|---|---|
| Rust | stable 1.80+ | 编译服务本体 |
| Git | 任意 | 获取源码 |
| Node.js | 18+ | **可选**，仅用于构建管理面板；不构建则用占位页 |

```bash
# 安装 Rust（如已有可跳过）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustc --version && cargo --version
```

### 2. 获取源码并构建

```bash
export PRISM_HOME=/opt/mcp-prism
sudo mkdir -p "$PRISM_HOME" && sudo chown "$USER":"$USER" "$PRISM_HOME"
git clone <your-repo-url> "$PRISM_HOME"
cd "$PRISM_HOME"
cargo build --release -j2      # 低配机器保留 -j2，避免编译期内存打满
```

> 如需管理面板，先构建前端：`cd frontend && npm ci && npm run build && cd ..`（不构建也能跑 MCP）。

### 3. 配置

```bash
cd "$PRISM_HOME"
cp .env.example .env

# 至少填写这两项（用随机值，切勿用示例值）
H1=$(openssl rand -hex 32); H2=$(openssl rand -hex 32)
sed -i "s|^MCP_PRISM_HMAC_SECRET=.*|MCP_PRISM_HMAC_SECRET=$H1|" .env
sed -i "s|^MCP_PRISM_ENCRYPTION_KEY=.*|MCP_PRISM_ENCRYPTION_KEY=$H2|" .env

# 按需填写上游 provider 的 key（不填的 provider 会自动 unavailable，不影响启动）
# 编辑 .env 填入 BRAVE_API_KEY / TAVILY_API_KEY / OPENALEX_API_KEY 等
```

**全部配置项含义、provider 写法（stdio / 远程）、代理与超时、排障对照表 → [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)**

### 4. 先手工验证能跑

```bash
cd "$PRISM_HOME"
./target/release/mcp-prism serve
```

另开一个终端：

```bash
curl -s http://127.0.0.1:8787/health
```

看到 `"status":"ok"` 即成功。`Ctrl-C` 停掉，接下来交给 systemd。

### 5. 注册为 systemd 服务（开机自启）

```bash
sudo tee /etc/systemd/system/mcp-prism.service > /dev/null <<'EOF'
[Unit]
Description=MCP Prism unified MCP gateway
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=/opt/mcp-prism
ExecStart=/opt/mcp-prism/target/release/mcp-prism serve
# stdio provider 依赖的解释器必须在 PATH 中，否则会 spawn ENOENT
Environment=PATH=/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin
Environment=HOME=/root
TimeoutStartSec=180
Restart=always
# 崩溃后快速重启：端口在 provider 初始化前已 bind，
# 新进程毫秒级即可连上（CHG-20261126）。
RestartSec=3
# 停服务时连带回收 stdio 子进程
KillMode=control-group
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now mcp-prism
```

若不希望用 root 运行（更安全），改用**用户级服务**：

```bash
mkdir -p ~/.config/systemd/user
# 把上面的 [Unit]/[Service]/[Install] 写进 ~/.config/systemd/user/mcp-prism.service
# 注意改 WorkingDirectory / ExecStart / HOME 为你自己的路径
systemctl --user daemon-reload
systemctl --user enable --now mcp-prism
loginctl enable-linger "$USER"     # 关键：让用户服务在开机时启动（无需登录）
```

### 6. 确认服务与自启

```bash
systemctl status mcp-prism --no-pager        # 用户级服务改用 systemctl --user
systemctl is-enabled mcp-prism               # 期望 enabled
curl -s http://127.0.0.1:8787/health         # 期望 status: ok
journalctl -u mcp-prism -f                   # 跟踪日志
```

> ✅ **端口在启动第一秒就已监听**：provider 初始化仍在 bind 之后进行（stdio 子进程串行握手 + 远程端点并发 `tools/list`，几十个 provider 时约需数十秒），此期间的连接会进入内核 listen backlog 排队，初始化完成后由 `axum::serve` 接续处理。客户端表现为**首次响应慢**，而不是 `ECONNREFUSED` / `fetch failed`。
>
> 由此两条推论：① 客户端请求超时应 ≥90s（建议 120s）；② 排队期间的请求**不会被提前处理**，`axum::serve` 在初始化完成后才开接，所以不会拿到「不完整」的 `tools/list`；某个 provider 起不来只会在初始化后显示为 `unavailable`，不阻塞整个工具面。

### 7. 接入客户端

本服务提供**两种工具面**，按你的客户端选择：

| 端点 | 工具名形态 | 适用场景 |
|---|---|---|
| `http://127.0.0.1:8787/mcp/{provider_id}` | **原名**，如 `pubmed_search` | 客户端按「服务名 + 工具名」寻址，或想控制上下文体积（单 provider 工具少） |
| `http://127.0.0.1:8787/mcp` | `{provider}__{tool}`，全量聚合 | 客户端支持懒加载/工具搜索，一次接入拿到全部工具 |

客户端配置示例（JSON，各客户端字段名可能不同）：

```json
{
  "mcpServers": {
    "prism-pubmed": { "url": "http://127.0.0.1:8787/mcp/pubmed" },
    "prism-all":    { "url": "http://127.0.0.1:8787/mcp" }
  }
}
```

> 若开启了 `MCP_PRISM_REQUIRE_CLIENT_KEY=true`，需先用 `/api/v1/admin/wrapped-keys` 签发 key 并在请求头携带（详见 `docs/DEPLOYMENT.md`）。

### 8. 升级

```bash
cd "$PRISM_HOME" && git pull && cargo build --release -j2
sudo systemctl restart mcp-prism   # 用户级：systemctl --user restart mcp-prism
```

---

## 这是什么

**MCP Prism（MCP 灵犀）** 面向 MCP 兼容的 Agent 运行时（如 Cursor、Claude Desktop、OpenClaw 等），在 **一台外网 VPS** 上提供：

- **单一 MCP 接入点**：Agent 侧只需配置 **一个 MCP 服务 + 一把聚合后的 API Key**，不再为几十个工具与代理牵丝攀藤。
- **高质量多源聚合**：将搜索、金融、学术、地图、政务与商业数据等能力，经适配层汇入同一套协议与响应规范（详见 [完整 API 清单](docs/PRD/2026-03-28-07-20-mcp-pool-rust-architecture-generated-complete-api-list.md)）。
- **上下文友好**：大量工具定义与路由细节留在服务端；Agent 侧 **embedding / 工具列表占用显著降低**，把 token 留给推理与任务本身。
- **凭据外置**：各数据源 Key 集中在 VPS 加密管理与轮换；**降低本地配置与代码泄露带来的凭据风险**（对比将密钥散落在本机多 MCP 配置中的模式）。

一句话：**一束请求进入棱镜，按需折射到正确下游；响应规范化后回到 Agent —— 像搜索引擎一样「快查」，又像堡垒一样「少暴露」。**

## 设计哲学

| 理念 | 含义 |
|------|------|
| **Prism（棱镜）** | 单一入口，多谱系输出 —— 统一协议下覆盖多类信息源。 |
| **灵犀** | 轻量智能路由（可选小模型）理解意图、选择适配器；**下游原始数据不二次灌入路由模型**，直接合并给上游 Agent。 |
| **Rust** | 高并发、低延迟、长期驻留外网服务的工程取向；内存安全与可预期性能利于 1.0 生产部署。 |
| **信息池** | 适配器池 + 缓存 + 配额 + 观测，形成可演进的数据面，而非一次性脚本集合。 |

## 核心能力（1.0 目标）

- **认证与租户**：聚合 API Key 校验、按客户端限流。
- **智能路由（可选）**：基于查询类型选择下游 API、并行/串行/降级策略；详见 [PRD §2.2.2](docs/PRD/PRD-mcp-pool-rust-architecture.md)。
- **适配器池**：搜索、金融、学术、地图、企业与政务等类别的 HTTP/gRPC 适配与 **响应规范化**。
- **缓存与韧性**：热点缓存、超时重试、健康检查与降级，缓解单点与配额抖动。
- **可观测性**：结构化日志、指标与追踪 ID，便于在 VPS 上排障。

更完整的功能编号、非功能指标与安全设计见 **[产品需求文档 (PRD)](docs/PRD/PRD-mcp-pool-rust-architecture.md)**。

## 架构一览

```text
Agent (MCP 客户端)
        │  MCP / HTTPS
        ▼
┌───────────────────────────────────┐
│  MCP Prism（Rust，部署于 VPS）      │
│  鉴权 · 限流 · 路由 · 适配器池 · 缓存 │
└───────────────────────────────────┘
        │  多路下游 API（各平台 Key 仅存服务端）
        ▼
外部信息源（搜索 / 金融 / 学术 / 政务 / 商业 …）
```

路由层若启用小模型，**仅参与「去哪查」**；**查到的正文/JSON 不再经该模型转发**，以降低延迟与成本，并避免无意义的信息压缩损失。

## 文档索引

| 文档 | 说明 |
|------|------|
| [PRD-mcp-pool-rust-architecture.md](docs/PRD/PRD-mcp-pool-rust-architecture.md) | 愿景、架构、功能/非功能需求、安全与里程碑 |
| [完整 API 清单](docs/PRD/2026-03-28-07-20-mcp-pool-rust-architecture-generated-complete-api-list.md) | 平台 · 官方文档链接 · 数据类型 · 认证与配额摘要（59 类来源调研底稿） |
| [部署指南](docs/DEPLOYMENT.md) | 环境变量、代理、缓存、容器化与 MCP 传输说明 |
| [统一 API 文档](docs/api/unified-search.md) | HTTP / MCP 端点、管理接口、工具列表 |

## 配置方式说明

很多 Node MCP 项目会把服务端配置写进 `config.json`。

**MCP Prism 不是这种模式。**

- **Rust 服务端配置**：使用 `.env` / `.env.local` / 系统环境变量
- **Agent 客户端配置**：仍然用你所使用的 MCP 客户端自己的配置文件

也就是说：

- `mcp-prism` 这个 Rust 服务本身，**不需要**单独的 `config.json`
- 如果你的 Cursor / Claude Desktop / OpenClaw / 自研 Agent 需要 JSON 配置，那份 JSON 是**客户端自己的 MCP 配置**，作用是告诉客户端去连哪一个 `mcp-prism` 服务

## 快速开始

### 1. 配置服务端

```bash
cp .env.example .env
```

最少需要改这些：

```bash
MCP_PRISM_HMAC_SECRET=replace-me
MCP_PRISM_ENCRYPTION_KEY=replace-me
MCP_PRISM_PROXY_MODE=direct
BRAVE_API_KEY=...
TAVILY_API_KEY=...
```

说明：

- 你**不需要**把所有 provider 的 key 都填满
- 只填你手里真正有的 key 即可
- 没填的 provider 会自动变成 unavailable，但服务仍然能启动

### 2. 启动服务

本地直接跑：

```bash
cargo run -- serve
```

或者容器方式：

```bash
docker compose up --build
```

默认监听：

- `http://127.0.0.1:8787`（MCP / API）
- `http://127.0.0.1:10950`（管理面板，浏览器直接打开）

管理面板自带 8 个视图（总览 / Provider / stdio 工具 / 工具全览 / Key 管理 / 缓存 / 配置 / 指标），构建细节与回滚见 [部署指南「管理面板」小节](docs/DEPLOYMENT.md#11-管理面板admin-console)。

先确认服务活着：

```bash
curl http://127.0.0.1:8787/health
curl http://127.0.0.1:8787/api/v1/providers
```

### 3. 签发给 Agent 的访问 key

如果你希望另一个 Agent 远程访问你的 MCP Prism，先签发一个 wrapped key：

```bash
curl -X POST http://127.0.0.1:8787/api/v1/admin/wrapped-keys \
  -H 'content-type: application/json' \
  -d '{"client_id":"cursor-prod","ttl_seconds":86400}'
```

返回结果里的 `token` 就是给 Agent 配的那把聚合 key。

## Agent 接入方式

MCP Prism 当前支持四种传输：

- HTTP JSON-RPC：`POST /mcp`
- WebSocket：`GET /mcp/ws`
- SSE：`GET /mcp/sse`
- stdio：`mcp-prism stdio`

在 Agent 挂载时，MCP Prism 还会主动返回一个**短索引摘要**：

- 放在 `initialize.instructions`
- 内容只保留“推荐怎么用 + 当前可用能力域 + 各域数量”
- 不展开长篇 provider 细节，避免撑大模型上下文
- 自动按客户端和语言偏好输出中英文短版本
- 可根据客户端提供的 domain hint 优先突出某类能力

如果客户端需要更细的说明，可再按需读取：

- `resources/read`
- 资源 URI：
  - `mcp-prism://capability-summary/en`
  - `mcp-prism://capability-summary/zh`

如果你的客户端支持在 `initialize` 时附加自定义 hint，可以传：

```json
{
  "_meta": {
    "mcpPrism": {
      "language": "zh-CN",
      "preferredDomain": "coding"
    }
  }
}
```

可用的 `preferredDomain` 示例：

- `coding`
- `research`
- `finance`
- `maps`
- `government`

### 场景 A：服务和 Agent 在同一台机器

这种情况下最简单，直接让客户端用 `stdio` 启动：

```bash
mcp-prism stdio
```

如果你的 MCP 客户端是 JSON 配置风格，思路通常是：

```json
{
  "mcpServers": {
    "mcp-prism": {
      "command": "mcp-prism",
      "args": ["stdio"]
    }
  }
}
```

这类配置适合同机部署。

### 场景 B：MCP Prism 部署在 VPS，另一个 Agent 远程访问

这种情况下，Agent 不直接启动 Rust 进程，而是配置一个**远程 MCP 地址**。

你需要把客户端指向以下任一入口：

- `https://your-domain.com/mcp`
- `wss://your-domain.com/mcp/ws`
- `https://your-domain.com/mcp/sse`

并在请求头里带上：

```text
Authorization: Bearer <wrapped-key>
```

如果你的客户端是 JSON 配置风格，通常会长成下面这种形式：

```json
{
  "mcpServers": {
    "mcp-prism-remote": {
      "transport": "http",
      "url": "https://your-domain.com/mcp",
      "headers": {
        "Authorization": "Bearer <wrapped-key>"
      }
    }
  }
}
```

如果客户端支持 WebSocket，也可以改成：

```json
{
  "mcpServers": {
    "mcp-prism-remote": {
      "transport": "websocket",
      "url": "wss://your-domain.com/mcp/ws",
      "headers": {
        "Authorization": "Bearer <wrapped-key>"
      }
    }
  }
}
```

注意：

- 不同客户端字段名可能不完全一样
- 但核心信息就三样：
  - 远程 MCP URL
  - 传输方式
  - `Authorization: Bearer <wrapped-key>`

## 什么时候用哪种方式

| 场景 | 推荐方式 |
|------|----------|
| 本机开发、同机 Agent | `stdio` |
| 远程 VPS 给多个 Agent 共用 | HTTP / WebSocket |
| 客户端只支持流式 HTTP | SSE |

## 一句话理解

- **Rust 服务怎么配**：看 `.env`
- **Agent 怎么连它**：看你的 MCP 客户端配置文件，把地址指向 `/mcp`、`/mcp/ws` 或 `/mcp/sse`
- **Node 常见的 `config.json` 替代物**：在这个项目里不是服务端配置，而是 Agent 客户端自己的 MCP 连接配置

## 品牌物料

- Logo 源文件：`materials/mcp-prism-logo.png`（棱镜折射光谱意象，适用于 README、演示与浅色/深色背景排版）。

## 许可与贡献

许可协议与贡献指南随 1.0 代码发布补充；在此之前欢迎通过 Issue 讨论适配器优先级与部署场景。

---

**MCP Prism** — *Refract many sources. Expose one door.*
