# 配置详解

> 面向部署者与维护者。部署步骤见 `README.md`「部署」，架构与开发规则见 `AGENTS.md` / `CLAUDE.md`。
> **本文档所有示例均为占位符**，请替换为你的真实值；切勿把真实密钥提交到仓库。

---

## 1. 配置来源与优先级

MCP Prism 只有**一套**配置机制：环境变量。

| 来源 | 说明 |
|---|---|
| 进程环境变量 | 优先级最高（systemd `Environment=`、shell `export`） |
| `.env` | 程序启动时由 `dotenvy` 读取（**不覆盖已存在的环境变量**） |
| `.env.local` | 同上，后读，适合本机私有覆盖 |

> 因此：systemd 里显式设置的变量**总是胜出**。若发现 `.env` 改了不生效，先查进程环境里是否已有同名变量。

配置文件一律不入库：`.env`、`.env.local`、`.env.bak*`、`config/prism/` 均在 `.gitignore` 中。

---

## 2. 服务端核心配置

| 变量 | 默认 | 说明 |
|---|---|---|
| `MCP_PRISM_HOST` | `127.0.0.1` | 监听地址。**默认只绑回环**，对外暴露需自行评估风险 |
| `MCP_PRISM_PORT` | `8787` | MCP + REST API 端口 |
| `MCP_PRISM_ADMIN_PORT` | `10950` | 管理面板端口；`0` 表示关闭面板 |
| `MCP_PRISM_LOG_FORMAT` | `text` | `text` 或 `json` |
| `MCP_PRISM_ENABLE_METRICS` | `true` | 是否暴露 `/metrics`（Prometheus 文本） |
| `MCP_PRISM_SSE_KEEPALIVE_SECONDS` | `15` | SSE 连接心跳间隔 |
| `MCP_PRISM_REQUEST_TIMEOUT_MS` | `12000` | **上游请求超时**。若某些工具上游较慢（如健康检查类 15s+），需调大 |

### 2.1 认证

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_REQUIRE_CLIENT_KEY` | `true` 时客户端必须携带 wrapped key |
| `MCP_PRISM_HMAC_SECRET` | 签发/校验 wrapped key 的 HMAC 密钥，**必填且保密** |
| `MCP_PRISM_ENCRYPTION_KEY` | 缓存中敏感字段的加密密钥，**必填且保密** |
| `MCP_PRISM_TRUST_STDIO_TRANSPORT` | `true` 时 stdio 传输免鉴权（本机子进程场景） |

生成示例（用你信任的随机源）：

```bash
openssl rand -hex 32   # 分别用于 HMAC_SECRET 与 ENCRYPTION_KEY
```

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
2. 改动此文件**必须重启**服务（子进程会话与工具索引仅在启动期建立）；纯 `.env` 参数改动可热重载。

### 3.2 远程型（HTTP MCP 端点）

通过 `MCP_PRISM_REMOTE_MCP_SERVERS_B64`（base64 后的 JSON 数组）配置，避免 dotenvy 处理引号时的转义问题：

```bash
# 原始 JSON
[
  {
    "id": "example_remote",
    "title": "示例远程 MCP",
    "url": "https://example.com/mcp",
    "headers": { "Authorization": "Bearer <your-token>" },
    "rpm": 20.0
  }
]
# 生成 B64
base64 -w0 servers.json
```

| 字段 | 说明 |
|---|---|
| `id` | 唯一标识，决定端点 `/mcp/{id}` 与工具前缀 |
| `url` | 上游 MCP 端点（streamable-http） |
| `headers` | 认证头等；凭据只放这里 |
| `search_types` / `search_tool` | 可选；用于把该端点纳入统一搜索 |

启动时会并发拉取各远程端点的 `tools/list` 并索引；单个端点失败只记 warn，不影响其余。

---

## 4. 代理

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_PROXY_MODE` | `direct`（直连）/ `system`（读系统代理）/ `custom`（用下列变量） |
| `MCP_PRISM_HTTP_PROXY` / `MCP_PRISM_HTTPS_PROXY` | 仅 `custom` 模式生效 |
| `MCP_PRISM_NO_PROXY` | 逗号分隔的直连白名单（域名或 IP） |

**要点**：国内可达的 API 应加入 `NO_PROXY` 直连；境外 API 才走代理。漏配会导致「明明能直连却超时」。

---

## 5. 缓存与限流

| 变量 | 说明 |
|---|---|
| `MCP_PRISM_CACHE_TTL_SECONDS` | 通用缓存 TTL |
| `MCP_PRISM_CACHE_TTL_REALTIME/DAILY/MONTHLY/YEARLY_SECONDS` | 按数据时效分档的 TTL |
| `MCP_PRISM_CACHE_PREFIX` | 缓存键前缀 |
| `MCP_PRISM_CLIENT_RPM` | 单客户端速率上限 |
| `MCP_PRISM_PROVIDER_DEFAULT_RPM` | provider 未单独指定时的默认 RPM |
| `REDIS_URL` | 留空则用进程内缓存；需要跨实例共享时再配 |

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

完整清单见 `.env.example`。

---

## 8. 校验与排障

```bash
curl -s http://127.0.0.1:8787/health                     # 总体健康
curl -s http://127.0.0.1:8787/api/v1/admin/stdio         # stdio provider 在线情况
curl -s -X POST http://127.0.0.1:8787/mcp/{id} \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

| 症状 | 原因 | 处置 |
|---|---|---|
| 某 provider `online=false`，日志 `spawn ... No such file or directory` | 可执行文件路径错，或 PATH 缺解释器 | 检查 `command` 与 systemd 的 `Environment=PATH=` |
| 某工具报 `error sending request`，同 provider 其他工具正常 | 上游慢于 `REQUEST_TIMEOUT_MS` | 实测上游耗时后调大该变量 |
| `GET /mcp/{id}` 返回 405 | 规范允许（GET 为可选推送流，本服务只实现 POST） | 客户端用 POST；无需处理 |
| 改了 `stdio_providers.json` 不生效 | 该文件仅在启动期加载 | 重启服务 |
| 改了 `.env` 不生效 | 进程环境已有同名变量（systemd 优先） | 改 systemd 的 `Environment=` 或重启 |
| 端口已被占用 | 存在旧进程 | `pkill -x mcp-prism` 后重启（**勿用 `pkill -f`**，会误杀自身） |
