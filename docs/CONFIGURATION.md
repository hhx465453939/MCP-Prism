# 配置详解

> 面向部署者与维护者。部署步骤见 `README.md`「5 分钟部署」，部署/升级/排障见 `docs/DEPLOYMENT.md`，
> 架构与开发规则见 `AGENTS.md` / `CLAUDE.md`。
> **本文档所有示例均为占位符**（`<token>`、`<host>`、`<id>`、`example.com`、`127.0.0.1`），
> 请替换为你的真实值；切勿把真实密钥、真实主机名或真实内网网段写进仓库。

---

## 1. 配置来源与优先级

MCP Prism 只有**一套**配置机制：环境变量。

| 来源 | 说明 |
|---|---|
| 进程环境变量 | systemd `Environment=`、shell `export` |
| `.env` | 启动时读取，**覆盖**同名进程变量（`from_filename_override`） |
| `.env.local` | 同上，后读，适合本机私有覆盖 |

> 语义：**`.env` / `.env.local` 是唯一可信源**，同名进程变量会被它们覆盖。
> 这样改 `.env` 后调 `POST /api/v1/admin/config/reload` 才真的生效；
> 若希望某个值不被 `.env` 覆盖，就不要把它写进 `.env`，只放在 systemd 单元里。

### 1.1 运行态配置文件（`config/prism/`，全部 `0600` + 已 gitignore）

除了环境变量，运行态数据落在 `config/prism/` 下的明文 JSON（**故意明文**，方便运维直查直改）：

| 文件 | 内容 | 生效方式 |
|---|---|---|
| `tokens.json` | 访问令牌（admin / client）及其 `profile` 暴露档位、撤销与宽限期状态 | 面板、`mcp-prism token ...` 或 `/api/v1/admin/tokens`；服务轮询 mtime 自动感知，**无需重启** |
| `stdio_providers.json` | stdio / npx 型 MCP 定义（command/args/env/cwd/rpm） | 改动后重启，或 `POST /api/v1/admin/config/reload`（增量同步，只动变更项） |
| `remote_providers.json` | 远程 HTTP/SSE 型 MCP 定义（url/fallback_url/headers/rpm 等） | 同上；文件不存在时会从 `.env` 的 `MCP_PRISM_REMOTE_MCP_SERVERS_B64` 自动导出一次 |
| `network.json` | 监听地址、面板监听、CIDR 来源白名单、回环保护 | 面板「网络」区或 `mcp-prism network set`；改监听需重绑，30 秒内未确认自动回滚 |
| `consumers.json` | 客户端登记（配置文件路径 / 容器名 / 基地址） | `mcp-prism fleet sync` 读取，用于批量更新各客户端 `mcporter.json` |

对应路径可用环境变量覆盖：`MCP_PRISM_TOKENS_FILE`、`MCP_PRISM_STDIO_PROVIDERS_FILE`、
`MCP_PRISM_REMOTE_PROVIDERS_FILE`、`MCP_PRISM_NETWORK_FILE`、`MCP_PRISM_CONSUMERS_FILE`。

配置文件一律不入库：`.env`、`.env.local`、`.env.bak*`、`config/prism/` 均在 `.gitignore` 中。

---

## 2. 服务端核心配置

| 变量 | 默认 | 说明 |
|---|---|---|
| `MCP_PRISM_HOST` | `127.0.0.1` | 监听地址。**默认只绑回环**，对外暴露需自行评估风险 |
| `MCP_PRISM_PORT` | `8787` | MCP + REST API 端口 |
| `MCP_PRISM_ADMIN_PORT` | `10950` | 管理面板（Next.js Studio Console）端口；`0` 表示关闭面板 |
| `MCP_PRISM_LOG_FORMAT` | `text` | `text` 或 `json` |
| `MCP_PRISM_ENABLE_METRICS` | `true` | 是否暴露 `/metrics`（Prometheus 文本） |
| `MCP_PRISM_SSE_KEEPALIVE_SECONDS` | `15` | SSE 连接心跳间隔 |
| `MCP_PRISM_REQUEST_TIMEOUT_MS` | `12000` | **上游 HTTP 请求超时**。若某些工具上游较慢（如健康检查类 15s+），需调大 |
| `MCP_PRISM_STDIO_TIMEOUT_MS` | 继承默认请求超时 | stdio MCP 子进程单次请求的超时覆盖；机械盘/冷启动 provider 启动慢时可单独调大 |

### 2.1 认证：静态令牌（推荐）

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_REQUIRE_CLIENT_KEY` | `true` 时 `/mcp*`、`/api/v1/*`、`/metrics` 必须携带有效令牌 |
| `MCP_PRISM_TOKENS_FILE` | 令牌库路径，默认 `config/prism/tokens.json`（**0600，自行 gitignore**） |

令牌携带方式（二者等价）：

```bash
# header
curl -H 'Authorization: Bearer <token>' http://127.0.0.1:8787/mcp ...
# URL（运维粘贴最省事）
curl 'http://127.0.0.1:8787/mcp?token=<token>' ...
```

- 令牌分两级：`admin`（可访问 `/api/v1/admin/*` 与面板）与 `client`（只能打 MCP 业务端点）。
- **`/api/v1/admin/*` 恒定要求 admin 级令牌**，不随 `MCP_PRISM_REQUIRE_CLIENT_KEY` 关闭；否则面板等于把改配置/发 key 的权限开放给能访问该端口的任何人。
- `/health`、`/` 与 Next.js 静态资源（`/_next/static/*`、根静态文件）恒定公开（探活 + 登录门渲染需要）。
- 首次启动若令牌库为空，会生成一枚 admin 令牌并**在日志里打印一次**；后续不再打印。
- 令牌与撤销状态持久化在磁盘，**重启不会复活已轮换/撤销的令牌**。
- 令牌字面形如 `prism_<kind>_<随机串>`；本文档不写任何真实令牌。

#### TokenProfile：每令牌暴露档位（v0.2.0）

`tokens.json` 中每条 `TokenRecord` 新增可选 `profile` 对象（`#[serde(default)]`）。**旧 `tokens.json` 没有 `profile` 字段时自动回退为 `full` + 不限制 provider，零破坏兼容**；也可以在 PATCH 时用 `null` 清空 `allowed_providers` / `rate_limit_rpm`。

| 字段 | 类型 | 默认 | 语义 |
|---|---|---|---|
| `exposure_mode` | `"smart"` \| `"scoped"` \| `"full"` | `"full"` | 决定 `/mcp`（及 `/mcp/sse`）的 `tools/list` 形态 |
| `allowed_providers` | `string[]` \| `null` | `null` | `null` = 允许全部 provider；`["finance","pubmed"]` = 仅允许列出的 provider id；`builtin` 始终允许 |
| `pinned_tools` | `string[]` | `[]` | `smart` 模式下额外直接暴露的热工具完整名（如 `pubmed__search`、`finance__get_quote`） |
| `max_direct_tools` | `integer` | `15` | `smart` 模式下 pinned 工具上限；`0` 视作默认 15，最大封顶 50 |
| `rate_limit_rpm` | `integer` \| `null` | `null` | 每令牌每分钟 `tools/call` 上限；`null` = 不额外限流（仍受全局/客户端 RPM 约束） |

`tokens.json` 示例（占位符）：

```json
{
  "tokens": [
    {
      "id": "<token-id>",
      "label": "cursor-smart",
      "kind": "client",
      "token": "<token>",
      "created_at": "2026-12-15T00:00:00Z",
      "revoked": false,
      "profile": {
        "exposure_mode": "smart",
        "allowed_providers": ["pubmed", "finance"],
        "pinned_tools": ["pubmed__search"],
        "max_direct_tools": 15,
        "rate_limit_rpm": 60
      }
    }
  ]
}
```

**三种档位行为：**

- **`smart`（推荐）**：`/mcp` 与 `/mcp/sse` 的 `tools/list` 只返回 4 个紧凑元工具 + 最多 `max_direct_tools` 个 `pinned_tools`：
  - `prism_list_servers()` — 列出当前令牌可见的 provider / 工具数量 / 类别；
  - `prism_search_tools(query, server?, limit?)` — 对实时工具目录做 BM25 / 加权关键词检索（provider 名、工具名、标题、描述、类别、标签、子串命中加权），只返回授权 provider；
  - `prism_describe_tool(tool)` — 原样返回上游工具的 `description` 与 `inputSchema`（工具面保真）；
  - `prism_call_tool(tool, arguments)` — 校验 `allowed_providers` 后忠实转发到上游，并在调用日志里记录调用归属。
  Smart 模式把 `tools/list` 控制在很小（目标 `<2K` tokens），懒加载/搜索/详情/调用的全链路都在服务端做 ACL；**未授权工具无法被搜索、描述或调用**（返回 `-32003` 权限拒绝）。
- **`scoped`**：`tools/list` 直接列出 `allowed_providers` 内所有工具（未设置 `allowed_providers` 时等同 `full` 的可见范围），不附带 4 个元工具。
- **`full`**：与旧版 `/mcp` 完全一致，直接列出全部允许的工具（`{provider}__{tool}` 命名），兼容客户端侧懒加载/工具搜索。

> `/mcp/{provider_id}` 与 `/mcp/{provider_id}/...` 的旧端点**不受 `profile` 影响**，工具名保持原名，100% 向后兼容；`profile` 只作用于聚合端点 `/mcp` 与 `/mcp/sse`。

#### 令牌管理 CLI

静态令牌可以不进面板、纯命令行管理（**服务停止时也能用**，改完 mtime 轮询自动生效，无需重启）：

```bash
mcp-prism token init-admin [--label web-admin]        # 首次建 admin；已有则拒绝
mcp-prism token reset-admin [--revoke-old]            # 急救：新 admin，绝不动 client 令牌
mcp-prism token create --kind client --label <name> \
  --mode smart --providers pubmed,finance --pin pubmed__search \
  --max-direct-tools 15 --rate-limit-rpm 60            # 新建（明文只打印一次）
mcp-prism token update <id> \
  --mode scoped --providers pubmed --pin none \
  --rate-limit-rpm 30 [--clear-rate-limit]             # 更新暴露档位/限流（--pin none 清空置顶）
mcp-prism token list [--reveal] [--show-revoked]      # 默认掩码
mcp-prism token rotate <id> [--grace-seconds N]       # 轮换，可留新旧重叠期
mcp-prism token revoke <id>                           # 撤销
mcp-prism token path                                  # 令牌库路径
```

- 档位参数（`--mode` / `--providers` / `--pin` / `--max-direct-tools` / `--rate-limit-rpm`）以 `mcp-prism token create --help` 为准；也可在 Studio Console 的 **Access & Keys** 或 `PATCH /api/v1/admin/tokens/{id}` 修改。
- 最后一枚 admin 令牌**不可撤销**（API 与 CLI 双重拦截），防止把自己锁在面板外。
- `--grace-seconds N`：旧令牌在 N 秒内继续有效，用于多客户端零 401 切换。
- 令牌库路径由 `MCP_PRISM_TOKENS_FILE` 决定（默认 `config/prism/tokens.json`）。

#### 管理 API v2（`/api/v1/admin/*`，均需 admin 令牌）

| 端点 | 用途 |
|---|---|
| `GET /api/v1/admin/servers` | 统一列出 `stdio` + `remote` + `builtin` provider（状态、工具数、延迟、传输、错误摘要） |
| `GET/POST /api/v1/admin/mcp-servers`、`POST /api/v1/admin/mcp-servers/{id}/{test,restart}`、`GET /api/v1/admin/mcp-servers/{id}/logs` | 单 provider 探测 / 重启 / 日志（面板 **Servers & Tools** 使用） |
| `GET/POST /api/v1/admin/tokens`、`PATCH/DELETE /api/v1/admin/tokens/{id}`、`POST /api/v1/admin/tokens/{id}/rotate` | 令牌与 `TokenProfile` CRUD、轮换（含宽限期）；只返回掩码 |
| `GET /api/v1/admin/connect-snippets?token_id=<id>` | 生成 6 类客户端接入片段（OpenClaw mcporter / openclaw.json / Claude Code / Cursor / Codex / Cherry Studio / Antigravity），不会泄漏无关令牌 |
| `POST /api/v1/admin/tools/try` | 沙箱化单工具试调用（带超时，记录调用日志） |
| `GET /api/v1/admin/env-status` | 环境密钥是否已配置（仅 `set/unset` 布尔 + 后 4 位掩码，**绝不返回明文**） |
| `GET /api/v1/admin/doctor` | 与 `mcp-prism doctor --json` 同口径的实时体检 |
| `GET /api/v1/admin/update/status`、`POST /api/v1/admin/update/{check,apply,rollback}` | 自更新状态与动作（同 CLI `update`） |

#### HMAC wrapped key（兼容保留，带过期语义）

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_HMAC_SECRET` | 签发/校验 wrapped key 的 HMAC 密钥，**必填且保密** |
| `MCP_PRISM_ENCRYPTION_KEY` | 缓存中敏感字段的加密密钥，**必填且保密** |
| `MCP_PRISM_TRUST_STDIO_TRANSPORT` | `true` 时 stdio 传输免鉴权（本机子进程场景） |

生成示例（用你信任的随机源）：

```bash
openssl rand -hex 32   # 分别用于 HMAC_SECRET 与 ENCRYPTION_KEY
```

### 2.2 `mcp-prism doctor` 体检

```bash
mcp-prism doctor          # 人类可读
mcp-prism doctor --json   # 结构化（同 /api/v1/admin/doctor）
```

- 检查项：配置加载、MCP（`MCP_PRISM_PORT`，默认 `8787`）与面板（`MCP_PRISM_ADMIN_PORT`，默认 `10950`）的绑定地址与监听可达性、`/health`、provider 数量/就绪情况。
- 当绑定地址**超出回环**时输出 `firewall hints`：给出可复制的 UFW/防火墙私网放行命令（用 `<private-subnet>` 占位），**只打印，绝不自动修改防火墙**。
- 没有专用 `doctor` 环境变量；它读取与 `serve` 相同的 `.env`、`config/prism/network.json` 与端口配置，因此请在目标主机上以同一用户/环境运行。
- 返回码：体检存在阻断性错误（如端口不可达）时非 0，可用于健康检查/监控脚本。

### 2.3 暴露面、舰队与导出 CLI

```bash
# 暴露面（监听地址 / 来源白名单）
mcp-prism network show
mcp-prism network set --preset localhost|lan|easytier|tailscale|all
mcp-prism network set --allowlist --allow-cidr <cidr>

# 接入片段（6 类客户端，可 --json）
mcp-prism connect all --host <host> --token-id <token-id>
mcp-prism connect cursor --host <host> --token-id <token-id> [--port 8787] [--json]

# 舰队：批量更新各客户端的 mcporter.json
mcp-prism fleet list
mcp-prism fleet preview          # 只算 diff，不写文件
mcp-prism fleet sync [--id <id>] # 备份 -> 原子写（0600）

# 可选：容器化导出与迁移打包（不触碰运行中的服务）
mcp-prism stack inspect [--json]
mcp-prism stack export-docker --out <dir> [--with-browser]
mcp-prism stack backup --out <dir> [--include-secrets]
```

要点：

- `network set` 拒绝把回环从监听地址里去掉（会切断本机客户端）；`0.0.0.0` 视为包含回环。
- `fleet preview` 输出的 token 一律打码；`sync` 只重写 `mcpServers[*].url`，其余字段原样保留。
- `stack backup` 默认脱敏（密钥置空），并会自检产物，发现残留明文密钥即报错；`--include-secrets` 需显式开启。

---

## 3. Provider 配置（两类）

### 3.1 stdio 型（本地子进程）

配置文件路径由 `MCP_PRISM_STDIO_PROVIDERS_FILE` 指定，默认 `config/prism/stdio_providers.json`：

```json
{
  "providers": [
    {
      "id": "example",
      "title": "示例 Provider",
      "category": "search",
      "command": "/path/to/executable",
      "args": ["mcp"],
      "env": { "EXAMPLE_API_KEY": "<your-api-key>" },
      "enabled": true,
      "search_capable": false,
      "rpm": 30.0
    }
  ]
}
```

| 字段 | 说明 |
|---|---|
| `id` | **唯一标识**，同时是工具名前缀（`{id}__{tool}`）与端点路径（`/mcp/{id}`） |
| `command` / `args` | 必须是**宿主机上真实存在**的可执行文件与参数 |
| `env` | 传给子进程的环境变量（凭据放这里） |
| `search_capable` | 仅当该 MCP 的搜索工具接受 `{query,count,format}` 时才设 `true`，否则保持 `false`（否则会生成会报错的假搜索工具） |
| `search_tool` | `search_capable=true` 时指定实际工具名 |
| `rpm` | 该 provider 的速率上限 |

**两条实践要点**：

1. `command` 依赖的解释器（node / python / uv 等）必须在**服务进程的 PATH** 中；systemd 下须显式设置 `Environment=PATH=...`，否则 `spawn ENOENT`。
2. 改动此文件后重启服务或调用 `POST /api/v1/admin/config/reload`（增量同步：只动变更项，不整体清空会话）。

### 3.2 远程型（HTTP MCP 端点）

通过 `MCP_PRISM_REMOTE_MCP_SERVERS_B64`（base64 后的 JSON 数组）或 `config/prism/remote_providers.json` 配置，避免 dotenvy 处理引号时的转义问题：

```json
[
  {
    "id": "example_remote",
    "title": "示例远程 MCP",
    "url": "https://example.com/mcp",
    "fallback_url": "https://fallback.example.com/mcp",
    "danger_accept_invalid_certs": false,
    "headers": { "Authorization": "Bearer <token>" },
    "rpm": 20.0
  }
]
```

| 字段 | 说明 |
|---|---|
| `id` | 唯一标识，决定端点 `/mcp/{id}` 与工具前缀 |
| `url` | 上游 MCP 端点（streamable-http；自动维护 `Mcp-Session-Id` 会话头） |
| `fallback_url` | 可选备用 URL；**仅在传输层失败时回退**：连接失败、超时、DNS/TLS 错误、HTTP 5xx/非 2xx 等。上游返回合法 JSON-RPC 应用/ACL 错误（例如 `{"error":{"code":-32001,"message":"access denied"}}`）时**立即返回错误，绝不重试 fallback**，避免把权限错误误当网络故障 |
| `danger_accept_invalid_certs` | 默认 `false`。设为 `true` 时**仅主上游（`url`）**使用跳过 TLS 校验的客户端（适合内网自签/IP 直连的私有网络主链路）；`fallback_url` 始终使用严格校验证书，不受此开关影响 |
| `headers` | 认证头等；凭据只放这里 |
| `search_types` / `search_tool` / `query_arg` / `limit_arg` | 可选；用于把该端点纳入统一搜索 |
| `rpm` | 该 remote provider 的速率上限 |

> **TLS 跳过只针对主上游**。推荐拓扑：主 `url` 走内网/覆盖网络（可配 `danger_accept_invalid_certs=true`），`fallback_url` 走公网 HTTPS（严格校验）；只在传输层失败时自动切换，公网兜底链路始终验证证书。

启动时会并发拉取各远程端点的 `tools/list` 并索引；单个端点失败只记 warn，不影响其余。`Mcp-Session-Id` 由 `initialize` 返回后在后续 `tools/list` / `tools/call` 自动携带。

---

## 4. 代理

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_PROXY_MODE` | `direct`（直连）/ `system`（读系统代理）/ `custom`（用下列变量） |
| `MCP_PRISM_HTTP_PROXY` / `MCP_PRISM_HTTPS_PROXY` | 仅 `custom` 模式生效 |
| `MCP_PRISM_NO_PROXY` | 逗号分隔的直连白名单（域名或 IP） |

**要点**：国内可达的 API 应加入 `NO_PROXY` 直连；境外 API 才走代理。漏配会导致「明明能直连却超时」。
自更新下载另有一套独立解析顺序（见 §8）：`MCP_PRISM_HTTPS_PROXY` → `HTTPS_PROXY` → `ALL_PROXY`（含小写写法）。

---

## 5. 缓存与限流

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_CACHE_TTL_SECONDS` | 通用缓存 TTL |
| `MCP_PRISM_CACHE_TTL_REALTIME/DAILY/MONTHLY/YEARLY_SECONDS` | 按数据时效分档的 TTL |
| `MCP_PRISM_CACHE_PREFIX` | 缓存键前缀 |
| `MCP_PRISM_CLIENT_RPM` | 单客户端速率上限 |
| `MCP_PRISM_PROVIDER_DEFAULT_RPM` | provider 未单独指定时的默认 RPM |
| `REDIS_URL` / `MCP_PRISM_REDIS_URL` | 留空则用进程内缓存；需要跨实例共享时再配 |

令牌级 `rate_limit_rpm`（见 `TokenProfile`）只对 MCP `tools/call` 计数，与全局 RPM 叠加生效。

---

## 6. 可选：小模型路由

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_ROUTER_ENABLE_LLM` | `true` 启用 LLM 辅助路由；`false` 走启发式 |
| `MCP_PRISM_ROUTER_BASE_URL` / `ENDPOINT` / `MODEL` / `API_KEY` | 路由模型接入参数 |

> 默认关闭。关闭时下游原始数据不经过任何模型，延迟与成本更低。

---

## 7. 上游 provider 密钥

各数据源 Key 直接以环境变量提供（只填你拥有的；未填的 provider 自动变为 unavailable，服务仍可启动）：

```
BRAVE_API_KEY / TAVILY_API_KEY / OPENALEX_API_KEY / OPENALEX_EMAIL
PUBMED_API_KEY / NCBI_API_KEY / METASO_API_KEY / ZHIPU_API_KEY
AMAP_API_KEY / TUSHARE_TOKEN / ...
```

完整清单见 `.env.example`。`GET /api/v1/admin/env-status` 只返回「已配置/缺失」与后 4 位掩码，**永不返回明文**。

---

## 8. 自更新（`mcp-prism update`）

```bash
mcp-prism update --check       # 默认动作：比较当前版本与最新 Release
mcp-prism update --apply       # 下载 -> 校验 SHA-256 -> 原子替换 + .prev -> 可选重启
mcp-prism update --rollback    # 用 <bin>.prev 恢复上一版
mcp-prism update --check --mirror https://ghfast.top   # 本次优先使用指定镜像
mcp-prism update --apply --force                       # 已是同版本也强制重装
```

`--check` / `--apply` / `--rollback` 互斥；不指定动作时按 `--check` 处理。发布资产命名：
`mcp-prism-v{ver}-{target}.tar.gz`（Windows 为 `.zip`），另附 `SHA256SUMS` 与 `latest.json`
（version / notes / 逐 target 的 filename、url、sha256、size）。支持目标：
`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`、
`x86_64-pc-windows-msvc`。

| 变量 | 默认 | 说明 |
|---|---|---|
| `MCP_PRISM_UPDATE_FEED` | `https://api.github.com/repos/hhx465453939/MCP-Prism/releases/latest` | Release 元数据入口；测试/镜像可覆盖 |
| `MCP_PRISM_GH_MIRRORS` / `GH_MIRRORS` | `https://ghfast.top`、`https://hk.gh-proxy.com` | GitHub 下载镜像链，逗号/空白分隔；`MCP_PRISM_GH_MIRRORS` 优先于 `GH_MIRRORS`；`--mirror` 再优先 |
| `MCP_PRISM_HTTPS_PROXY` / `HTTPS_PROXY` / `ALL_PROXY` | 无 | 自更新出站代理（含小写写法）；`MCP_PRISM_HTTPS_PROXY` 优先级最高 |
| `MCP_PRISM_AUTO_UPDATE` | `false` | `true` 时被动检查发现更新后自动应用；默认只缓存状态用于面板横幅，绝不静默重启 |
| `MCP_PRISM_UPDATE_DISABLED` | `false` | `true` 时完全禁用自更新（不检查、不下载、不自动应用；CLI/API 明确报错） |
| `MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS` | `21600`（6 小时） | 后台被动检查周期；`0` 关闭后台检查 |
| `MCP_PRISM_RESTART_SERVICE` | `mcp-prism.service` | 更新/回滚后通过 `systemctl --user try-restart` 重启的服务名 |
| `MCP_PRISM_BIN_PATH` | 当前可执行文件 | 覆盖原子替换目标（测试/自定义路径） |
| `MCP_PRISM_TARGET` | 编译期目标三元组 | 覆盖平台资产选择（交叉发布/测试） |

**安全与原子性：**

- 下载后必须获得期望 SHA-256（来自 `latest.json` 或 `SHA256SUMS`）；**缺失或不匹配都中止，现有二进制保持原样**。
- 原子替换顺序：下载 → 校验 → 解包到 `<bin>.new` → `chmod 0755` → 旧文件 `<bin>.prev` → `<bin>.new` 改名上线；`--rollback` 反向恢复并保留错误处理。
- 重启策略：`--apply` / `--rollback` 检测到 `systemd --user` 时调用 `systemctl --user try-restart <service>`；不可用时只打印手工重启提示，**不会杀掉当前进程**。
- 面板 **Settings & Updates** 卡片与 `/api/v1/admin/update/{status,check,apply,rollback}` 提供同一能力。

> **发布前门禁**：任何 push 前在仓库根目录运行 `python3 scripts/public_release_audit.py --strict`，必须退出 0 且打印 `PASS: 0 hits`。个人主机名/内网段黑名单放仓外文件，用 `--extra-deny-file <path>` 传入，不要提交进仓库。

---

## 9. 校验与排障

```bash
mcp-prism doctor                                          # 一键体检（首选）
curl -s http://127.0.0.1:8787/health                      # 总体健康
curl -s http://127.0.0.1:8787/api/v1/providers            # provider 在线情况
curl -s -H 'Authorization: Bearer <admin-token>' \
  http://127.0.0.1:8787/api/v1/admin/stdio                # stdio provider 在线情况
curl -s -X POST http://127.0.0.1:8787/mcp/{id} \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

| 症状 | 原因 | 处置 |
|---|---|---|
| 面板 `:10950` 打开超时，但本机 `127.0.0.1:10950` 正常 | 主机防火墙拦住私网/LAN 入口 | 运行 `mcp-prism doctor` 看 firewall hints，按提示仅对 `<private-subnet>` 放行 `10950`（勿对 WAN 全开） |
| `doctor` 报端口不可达 | 服务未启动或绑定地址/端口不一致 | 检查 `MCP_PRISM_HOST` / `MCP_PRISM_PORT` / `MCP_PRISM_ADMIN_PORT` 与 `network.json` |
| 某 provider `online=false`，日志 `spawn ... No such file or directory` | 可执行文件路径错，或 PATH 缺解释器 | 检查 `command` 与 systemd 的 `Environment=PATH=` |
| 某工具报 `error sending request`，同 provider 其他工具正常 | 上游慢于 `REQUEST_TIMEOUT_MS` | 实测上游耗时后调大该变量；stdio provider 可另调 `MCP_PRISM_STDIO_TIMEOUT_MS` |
| 主上游挂了但 fallback 没触发 | 上游返回的是 JSON-RPC 应用/ACL 错误（属正常语义，设计上不回退） | 看调用日志中的 JSON-RPC 错误码/消息；只有传输层/5xx 失败才回退 `fallback_url` |
| fallback 也没通，主上游自签 IP 证书报错 | `danger_accept_invalid_certs=true` 只作用于主上游 | 确认主 `url` 的 provider 配置了该开关；fallback 必须使用受信任证书 |
| `GET /mcp/{id}` 返回 405 | 规范允许（GET 为可选推送流，本服务只实现 POST） | 客户端用 POST；无需处理 |
| 改了 `stdio_providers.json` 不生效 | 该文件仅在启动期加载 | 重启服务或调用 `POST /api/v1/admin/config/reload` |
| 改了 `.env` 不生效 | 进程环境已有同名变量（systemd 优先） | 改 systemd 的 `Environment=` 或重启 |
| `update --apply` 报 SHA-256 mismatch | 下载被镜像/代理截断或篡改 | 现有二进制未动；重试或换 `--mirror`/清代理后重跑 |
| `update` 报 checksum 缺失 | Release 未附 `SHA256SUMS`/`latest.json` 对应项 | 不覆盖二进制；检查 Release 产物完整性 |
| `update` 提示 disabled | `MCP_PRISM_UPDATE_DISABLED=true` | 取消该变量后重试 |
| 端口已被占用 | 存在旧进程 | `pkill -x mcp-prism` 后重启（**勿用 `pkill -f`**，会误杀自身） |
