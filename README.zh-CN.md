# MCP 灵犀 · MCP Prism

<p align="center">
  <img src="materials/mcp-prism-logo.png" alt="MCP Prism logo — 一束光经棱镜折射为多源信息谱" width="420">
</p>

<p align="center">
  <strong>一个 URL + 一把 API Key，接入几十个 MCP 工具服务</strong><br/>
  <em>Smart Gateway · Next.js 15 Studio Console · Rust 单二进制 · GitHub Release 自更新</em>
</p>

<p align="center">
  <b>中文文档</b> · <a href="README.md">English</a>
</p>

---

## v0.2.0 新特性

| 能力 | 带来的变化 |
|---|---|
| **1 URL + 1 API Key 智能网关** | 所有客户端只需连 `http://<主机>:8787/mcp` 并携带一枚令牌。令牌的暴露档位决定工具面：`smart`（4 个元工具 + 置顶热工具）、`scoped`（选定 provider 包）、`full`（全量，兼容旧行为）。 |
| **Next.js 15 Studio Console** | 5 个工作台（总览与快速接入 / 服务器与工具 / 访问与密钥 / 活动与缓存 / 设置与更新），支持 `⌘K`、暗亮主题和 Try-Tool 在线试调用。静态导出后编译进 Rust 二进制——**生产环境零 Node 运行时**。 |
| **`mcp-prism doctor`** | 一条命令检查绑定地址、监听可达性、`/health`、provider 就绪情况，并给出防火墙放行提示（只打印可复制命令，绝不自动改防火墙）。 |
| **GitHub Release 自更新** | `mcp-prism update --check / --apply / --rollback`：镜像回退、代理感知、严格 SHA-256 校验、原子替换、`.prev` 回滚；Linux/macOS 一行 `scripts/install.sh` 安装。 |
| **接入片段生成** | `mcp-prism connect [client]`（以及 `GET /api/v1/admin/connect-snippets`）生成可直接粘贴的配置：OpenClaw（`mcporter` / `openclaw.json`）、Claude Code、Cursor、Codex、Cherry Studio、Antigravity。 |
| **传输语义修正** | 透传上游流式 HTTP 的 `Mcp-Session-Id`；`fallback_url` **仅在传输层/5xx 失败时触发**（JSON-RPC 应用/ACL 错误立即返回，不回退）；主上游可按 provider 显式跳过 TLS 校验，fallback 始终严格校验。 |
| **向后兼容** | 既有 `/mcp/{provider_id}`、`config/prism/*.json`、`.env` 键与旧 `tokens.json` 条目全部可用；没有 `profile` 字段的旧令牌默认按 `full` 处理。 |

---

## 它在栈里的位置：智能体农场的基础设施

MCP Prism 是**多智能体系统的「工具 / 数据面」**。它只回答一个问题：
*我的多个智能体共享哪些外部能力，又该如何安全地触达它们？*

当同时运行很多智能体（**一个智能体农场**）时，如果每个都自己接一遍 provider，就会失控：
密钥各存一份、工具列表各拷一遍、限流各算一套、出了事没有统一观测。解法是架构性的——
把控制面拆成两块，并与 [Magpie](https://github.com/yetone/magpie) 配对：

| 层 | 项目 | 职责 |
|---|---|---|
| **模型 / LLM 面** | [**Magpie**](https://github.com/yetone/magpie) | 模型路由、provider 密钥、配额、降级——LLM 流量的统一网关 |
| **工具 / 数据面** | **MCP Prism**（本仓库） | MCP server 聚合、工具面管理、上游数据凭据、缓存、限流 |

Magpie 管「用哪个模型思考」，MCP Prism 管「它能用哪些工具行动」。
于是每个智能体**不持有任何 provider 凭据、不重复配置工具**——从第 1 个加到第 10 个，
边际成本几乎为零。

### 推荐组合（最佳实践）

1. **部署 Magpie** 承载 LLM 流量：模型、密钥、降级只配一处。
2. **部署 MCP Prism** 承载工具 / 数据流量：上游源与凭据只配一处。
3. **让每个智能体**（OpenClaw、Claude Code、Cursor、Codex、Cherry Studio、Antigravity、
   自研运行时）都只连 **`http://<主机>:8787/mcp` + 一枚 Prism 令牌**。
4. **横向扩容**：新智能体天然继承完整工具能力——一个 URL、一把 key，无需逐个接线。

> 两个网关默认都只绑回环地址。对外暴露请显式处理（反向代理 + 鉴权），
> 并确保上游凭据只存在于服务端。

---

## 智能网关：1 URL + 1 API Key

Prism 令牌在服务端携带**暴露档位**（`config/prism/tokens.json` 的 `profile` 字段）。同一个端点、
同一枚令牌，不动客户端配置就能切换工具面：

| `exposure_mode` | `/mcp` 与 `/mcp/sse` 的 `tools/list` | 适用场景 |
|---|---|---|
| **`smart`**（推荐） | 4 个紧凑元工具——`prism_list_servers`、`prism_search_tools`、`prism_describe_tool`、`prism_call_tool`——外加至多 `pinned_tools`（默认 ≤15）个热工具 | 希望工具上下文很小、但仍能触达全部授权 provider 的智能体 |
| **`scoped`** | 只直接列出 `allowed_providers` 内的工具 | 领域专属包（如只做金融、只做科研的智能体） |
| **`full`** | 全部授权工具（旧版聚合工具面） | 期望全量列出 / 客户端侧懒加载的既有客户端 |

- **搜索与描述**：`prism_search_tools` 用 BM25 / 加权关键词对实时目录排序（`query`、可选
  `server` / `limit`）；`prism_describe_tool` 原样返回上游 `description` 与 `inputSchema`；
  `prism_call_tool` 忠实转发参数并记录调用归属。
- **全链路 ACL**：`allowed_providers` 在发现、描述、执行三个环节都生效——未授权 provider
  既搜不到、也调不动，无法绕过。
- **置顶工具**：把常用工具名（如 `pubmed__search`）写进 `pinned_tools`，即与 4 个元工具一起
  直接出现在 `tools/list`。
- **旧端点零改动**：`http://<主机>:8787/mcp/{provider_id}` 保留原工具名与行为，可渐进迁移。

最小客户端配置（任意支持 Streamable HTTP 的 MCP 客户端）：

```json
{
  "mcpServers": {
    "prism": {
      "url": "http://<主机>:8787/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

也可以让 Prism 直接生成片段：

```bash
mcp-prism connect cursor --host <主机> --token-id <token-id>
mcp-prism connect openclaw-mcporter --host <主机> --token-id <token-id>
```

支持的客户端目标：`openclaw-mcporter`、`openclaw-json`、`claude-code`、`cursor`、`codex`、
`cherry-studio`、`antigravity`。相同片段也可在 Studio Console 的 **Quick Connect** 卡片和
`GET /api/v1/admin/connect-snippets` 获取。

---

## Next.js 15 Studio Console

管理面板是 **Next.js 15 静态导出**（`frontend/out/`），通过 `rust-embed` 编译进 Rust 二进制，
生产主机**不需要 Node.js**：

| 工作台 | 路由 | 亮点 |
|---|---|---|
| **总览与快速接入** | `/` | KPI 条、Quick Connect 卡片（令牌 + 主机选择 + 6 类客户端片段 + 一键复制）、服务器健康条、更新提示 |
| **服务器与工具** | `/servers` | 统一 `stdio` / `remote` / `builtin` 表格，探测 / 重启 / 日志抽屉，增改弹窗，Tool Explorer 与 **Try-Tool** 在线试调用 |
| **访问与密钥** | `/keys` | 客户端令牌卡片（掩码、暴露档位、provider 范围、最近使用）、档位编辑抽屉（模式 / 允许 provider / 置顶工具）、带宽限期轮换、撤销；admin 令牌与 wrapped key 页签 |
| **活动与缓存** | `/activity` | 自动刷新的调用日志（过滤 / 搜索）、缓存命中与统计（预热 / 失效）、轻量延迟迷你图 |
| **设置与更新** | `/settings` | 软件更新卡片（检查 / 立即更新重启 / 回滚、镜像、发布说明）、网络与可达性（`doctor` 结果 + 防火墙片段）、凭据保险箱状态（仅掩码）、热重载、Stack 导出/导入 |

- **`⌘K`** 命令面板：快速跳转服务器、工具与操作。
- **暗 / 亮主题**切换并持久化到 `localStorage`；`Inter` + `JetBrains Mono`，单色 + emerald 状态点的
  开发者控制台风格（没有深蓝「后台管理」味）。
- 浏览器打开 `http://<主机>:10950`，用 admin 令牌登录；`MCP_PRISM_ADMIN_PORT=0` 可关闭面板监听。

---

## `mcp-prism doctor`

```bash
mcp-prism doctor          # 可读体检报告
mcp-prism doctor --json   # 机器可读（与 GET /api/v1/admin/doctor 同结构）
```

检查配置加载、绑定地址与监听可达性（MCP `8787`、面板 `10950`）、`/health`、provider 数量/就绪度；
当绑定地址超出回环时，打印**可复制的防火墙放行命令**（绝不自动修改防火墙）。
它专门用于快速区分「面板被防火墙挡了」和「服务根本没起来」。

---

## GitHub Release 自更新

GitHub Actions 为 `x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、
`aarch64-apple-darwin`、`x86_64-pc-windows-msvc` 构建单二进制，并生成 `SHA256SUMS` 与 `latest.json`。

```bash
# 一行安装（Linux / macOS；校验 SHA-256，可选配置 systemd --user 单元）
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash

# 或用镜像安装
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh \
  | bash -s -- --mirror https://ghfast.top

# 已安装二进制：检查 / 应用 / 回滚
mcp-prism update --check
mcp-prism update --apply
mcp-prism update --rollback
```

- 查询 GitHub Releases（`MCP_PRISM_UPDATE_FEED` 可指向镜像/测试源）。
- 主地址失败时按 `MCP_PRISM_GH_MIRRORS` / `GH_MIRRORS` 的镜像链重试，自动感知代理；**SHA-256
  不匹配即中止**，绝不覆盖现有二进制。
- 原子替换：下载 → 校验 → 解包到 `<bin>.new` → 保留 `<bin>.prev` → 重命名上线；`--rollback`
  恢复上一版原始字节；`--force` 允许重装同版本。
- `MCP_PRISM_AUTO_UPDATE=true`（默认 `false`）才允许后台自动更新；否则每 6 小时的被动检查只缓存
  发布元数据用于面板提示，绝不静默重启。
- 面板「设置与更新」卡片提供 **Check Now / Update & Restart / Rollback**；`systemd --user` 下为平滑
  重启（详见 `docs/DEPLOYMENT.md`）。

---

## 痛点：为什么需要它

| 痛点 | 现实场景 | 后果 |
|---|---|---|
| **工具爆炸** | 接 10 个 MCP server 就有 100+ 个工具定义 | 系统提示被工具 schema 吃满，token 成本飙升，模型注意力被稀释 |
| **凭据散落** | 每个 server 一把 key，分别写在各客户端配置里 | 任意一份配置泄露或误提交就全盘皆输；轮换要逐处改 |
| **配置漂移** | 多台机器、多个 agent 各配一套 | 新增一个数据源要改 N 处，版本不一致导致行为诡异 |
| **传输协议混杂** | stdio / SSE / streamable-http 各有各的坑 | 换个客户端就踩兼容性，调试成本高 |
| **配额失控** | 多个付费源配额分散 | 单源被打爆（429），其他源却闲着 |
| **缺乏观测** | 出问题只能看客户端日志 | 不知道哪个源慢、哪个超时、哪个在限流 |

| 痛点 | 本项目的做法 |
|---|---|
| 工具爆炸 | `/mcp` 的 Smart 档位只暴露 4 个元工具 + 置顶工具；每令牌可选 `scoped` / `full`；`/mcp/{id}` 原样保留 |
| 凭据散落 | 上游 Key 只存服务端 `.env`；对外只发一枚 Prism 令牌 |
| 配置漂移 | 一份 stdio 清单 + 一份远程清单，改一处全局生效 |
| 传输协议混杂 | 对外统一 streamable HTTP（含 SSE）；对内统一适配 stdio 子进程与远程端点（含 `Mcp-Session-Id` 与仅传输层回退） |
| 配额失控 | 按 provider 独立 rpm + 令牌/客户端 rpm（含令牌级 `rate_limit_rpm`）+ 缓存平滑 |
| 缺乏观测 | `/health`、`/metrics`、`/api/v1/admin/*`、`mcp-prism doctor` 与内嵌 Studio Console |

> **设计底线：工具面保真。** 透传上游工具时原样保留 `description` 与 `inputSchema`（仅可加来源前缀），
> 绝不因聚合而让下游 agent 误用工具。

---

## 5 分钟部署

> 下文用 `$PRISM_HOME` 代表安装目录，请按实际路径替换。

### 1. 安装

**方式 A — 预编译 Release（推荐）：**

```bash
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash
```

安装脚本会自动选择平台资产、校验 SHA-256、安装二进制，并可选写入 `systemd --user` 单元；
详见 `scripts/install.sh --help`。

**方式 B — 从源码构建：**

| 依赖 | 版本要求 | 用途 |
|---|---|---|
| Rust | stable 1.80+ | 编译服务本体 |
| Git | 任意 | 获取源码 |
| Node.js + pnpm | Node 20+、pnpm 9+ | 构建内嵌 Next.js 控制台（`frontend/out/`） |

```bash
export PRISM_HOME=/opt/mcp-prism
sudo mkdir -p "$PRISM_HOME" && sudo chown "$USER":"$USER" "$PRISM_HOME"
git clone https://github.com/hhx465453939/MCP-Prism.git "$PRISM_HOME"
cd "$PRISM_HOME"

pnpm --dir frontend install
pnpm --dir frontend build          # Next.js 静态导出 -> frontend/out/
CARGO_BUILD_JOBS=2 cargo build --release   # 把 frontend/out/ 嵌入二进制
```

> 8 GB 内存机器请**顺序**构建（先前端后 Rust）并保持 `CARGO_BUILD_JOBS=2`。
> 未构建 `frontend/out/` 时 Rust 仍可编译，面板回落占位页，MCP/API 服务不受影响。

### 2. 配置

```bash
cd "$PRISM_HOME"
cp .env.example .env

# 至少填写这两项（用随机值，切勿用示例值）
H1=$(openssl rand -hex 32); H2=$(openssl rand -hex 32)
sed -i "s|^MCP_PRISM_HMAC_SECRET=.*|MCP_PRISM_HMAC_SECRET=$H1|" .env
sed -i "s|^MCP_PRISM_ENCRYPTION_KEY=.*|MCP_PRISM_ENCRYPTION_KEY=$H2|" .env

# 只填你真正拥有的上游 provider key；不填的 provider 会自动 unavailable，不影响启动
```

**全部配置项含义（服务设置、令牌档位、两类 provider 写法、代理与超时、`update`、`doctor`、缓存）→
[`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)**

### 3. 启动并验证

```bash
cd "$PRISM_HOME"
./target/release/mcp-prism serve
```

另开终端：

```bash
./target/release/mcp-prism doctor      # 绑定 / 监听 / 健康 / provider / 防火墙提示
curl -s http://127.0.0.1:8787/health   # 期望 {"status":"ok",...}
```

浏览器打开 `http://<主机>:10950` 进入 Studio Console。首次启动且令牌库为空时，会生成一枚 admin
令牌并在日志里打印一次；也可用 `mcp-prism token list --reveal` 或直接读
`config/prism/tokens.json`。

### 4. 创建 Smart 令牌并接入客户端

```bash
# 创建 client 令牌，使用 Smart 档位（可置顶热工具）
mcp-prism token create --kind client --label cursor-smart \
  --mode smart --pin pubmed__search

# 生成可直接粘贴的客户端片段
mcp-prism connect cursor --host <主机> --token-id <token-id>
```

完整档位参数（`--providers`、`--pin`、`--max-direct-tools`、`--rate-limit-rpm`）见
`docs/CONFIGURATION.md` 与 `mcp-prism token create --help`。

### 5. 注册为 systemd --user 服务（开机自启）

```bash
mkdir -p ~/.config/systemd/user
# 将 docs/DEPLOYMENT.md 中的完整单元写入 ~/.config/systemd/user/mcp-prism.service
systemctl --user daemon-reload
systemctl --user enable --now mcp-prism
loginctl enable-linger "$USER"     # 关键：无需登录即可开机自启
```

同时支持系统级单元（`/etc/systemd/system/mcp-prism.service`）；完整模板、防火墙指引见
`docs/DEPLOYMENT.md`。

### 6. 升级

```bash
mcp-prism update --check       # 与最新 GitHub Release 比较版本
mcp-prism update --apply       # 校验 SHA-256、原子替换、保留 .prev
mcp-prism update --rollback    # 需要时恢复上一版
```

---

## 架构一览

```text
Agent / 智能体（MCP 客户端） ── 1 URL + 1 token ──► http://<主机>:8787/mcp
                                                        │
                    ┌───────────────────────────────────▼──────────────────────────────┐
                    │  MCP Prism（Rust，单二进制）                                      │
                    │  鉴权 / TokenProfile / smart gateway / 路由 / 适配器池 / 缓存 / 限流 │
                    │  内嵌 Next.js 15 Studio Console（:10950）                         │
                    └───────────────────────────────────┬──────────────────────────────┘
                                                        │  多路下游 API / MCP 端点
                                                        ▼
                    外部信息源（搜索 / 金融 / 学术 / 地图 / 政务 / 商业 …）
```

路由层若启用小模型，**仅参与「去哪查」**；**查到的正文/JSON 不再经该模型转发**，以降低延迟与成本，
并避免无意义的信息压缩损失。

## 文档索引

| 文档 | 说明 |
|---|---|
| [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) | 全部配置项、`TokenProfile` 字段、两类 provider 写法、`fallback_url`/TLS 语义、`doctor` 与 `update` 环境变量、排障 |
| [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) | `install.sh` 安装、`systemd --user`、防火墙放行、Next.js 面板资源校验、多机自更新、容器部署 |
| [`AGENTS.md`](AGENTS.md) · [`CLAUDE.md`](CLAUDE.md) | 架构约定与贡献者/AI agent 规范 |

## 品牌物料

- Logo 源文件：`materials/mcp-prism-logo.png`（棱镜折射光谱意象，适用于 README、演示与浅色/深色背景排版）。

## 许可与贡献

详见 [LICENSE](LICENSE)。

---

**MCP Prism（MCP 灵犀）** — *Refract many sources. Expose one door.*
