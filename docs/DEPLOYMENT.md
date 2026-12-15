# MCP Prism 部署指南

> 最后更新: 2026-12-15 | 范围: v0.2.0（Smart Gateway + Next.js 15 Studio Console + `doctor` + 自更新）
>
> 所有主机名 / 内网网段 / 路径均为占位符（`<host>`、`<private-subnet>`、`<PRISM_HOME>`），
> 请按实际环境替换；不要把真实值写进公开仓库。

---

## 1. 前提

- 运行预编译 Release：无需 Rust / Node；Linux（x86_64 或 aarch64）或 macOS（Apple Silicon）或 Windows（x86_64）。
- 从源码构建：Rust stable 1.80+；构建内嵌 Studio Console 时另需 Node.js 20+ 与 pnpm 9+（**仅构建期**，生产环境零 Node 运行时）。
- 至少一组可用 provider 凭据，或只用无需 key 的 OpenAlex / PubMed。
- 低内存构建纪律：8 GB RAM 机器请顺序构建（先 Next.js 后 Rust），并设置 `CARGO_BUILD_JOBS=2`。

---

## 2. 安装

### 方式 A：预编译 Release（推荐）

```bash
# 一行安装（Linux / macOS）：自动选择平台资产、校验 SHA-256、安装二进制
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash

# 或先下载脚本查看参数（--mirror 等）再执行
curl -fsSL -o install.sh https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh
bash install.sh --help
bash install.sh --mirror https://ghfast.top
```

`install.sh` 的职责：

- 识别平台与架构，下载 `mcp-prism-v<ver>-<target>.tar.gz`（或 `.zip`）；
- 用 Release 附带的 `SHA256SUMS` 校验；**校验失败不落盘/不替换**；
- 安装二进制到用户目录（或指定目录），可选写入 `systemd --user` 单元；
- 安装结束后打印防火墙放行提示（仅提示，不自动改防火墙）。

### 方式 B：从源码构建

```bash
export PRISM_HOME=/opt/mcp-prism
sudo mkdir -p "$PRISM_HOME" && sudo chown "$USER":"$USER" "$PRISM_HOME"
git clone https://github.com/hhx465453939/MCP-Prism.git "$PRISM_HOME"
cd "$PRISM_HOME"

# 1) Next.js 15 静态导出（先构建前端）
pnpm --dir frontend install
pnpm --dir frontend build          # 产出 frontend/out/

# 2) Rust 单二进制（编译期通过 rust-embed 嵌入 frontend/out/）
CARGO_BUILD_JOBS=2 cargo build --release
```

产物即 `target/release/mcp-prism`，无需拷贝任何静态文件。若未构建 `frontend/out/` 直接编译，
面板显示占位页并给出构建命令；MCP/API 服务不受影响。

---

## 3. 配置环境变量

最小可运行配置：

```bash
cp .env.example .env
```

建议至少设置（值用随机 32 字节 hex）：

```bash
MCP_PRISM_HMAC_SECRET=<random-hex-32B>
MCP_PRISM_ENCRYPTION_KEY=<random-hex-32B>
```

生成随机值：

```bash
openssl rand -hex 32
```

上游 key 只填你真正拥有的；未填的 provider 自动变为 `unavailable`，服务照常启动。示例：

```bash
BRAVE_API_KEY=<your-key>
OPENALEX_EMAIL=<you@example.com>
```

> `.env` / `.env.local` / `config/prism/` 均已 gitignore；权限保持 `0600`，备份文件同样 `chmod 0600`。
> 完整变量表、`TokenProfile`、`fallback_url` / TLS 跳过语义、`update` 环境变量见
> [`docs/CONFIGURATION.md`](CONFIGURATION.md)。

---

## 4. 启动与验证

```bash
# 直接运行（首次验证）
./target/release/mcp-prism serve

# 或 systemd --user（见 §6）
```

默认监听：

- `http://127.0.0.1:8787` — MCP + REST API
- `http://127.0.0.1:10950` — Next.js Studio Console

检查服务：

```bash
curl -s http://127.0.0.1:8787/health
curl -s http://127.0.0.1:8787/api/v1/providers
curl -s http://127.0.0.1:8787/metrics
```

### `mcp-prism doctor`（首选排障入口）

```bash
mcp-prism doctor          # 人类可读：绑定/监听/健康/provider/防火墙提示
mcp-prism doctor --json   # 结构化的同一份报告
```

- 校验配置加载、MCP（默认 `8787`）与面板（默认 `10950`）的监听可达性、`/health`、provider 就绪情况；
- 绑定地址超出回环时，输出 `firewall hints`（可复制的私网放行命令），**不自动执行**；
- 与 `GET /api/v1/admin/doctor` 共用同一套判定逻辑（需 admin 令牌）。

---

## 5. 防火墙与可达性（UFW / 私网放行）

`doctor` 检测到非回环绑定时会打印提示。典型场景：服务已起、本机 `127.0.0.1:10950` 正常，
但 LAN / 覆盖网络访问 `http://<host>:10950` 超时 —— 多半是主机防火墙默认 deny。

**原则：只对可信私网放行，绝不对 WAN 写 `0.0.0.0/0`。**

```bash
# 查看状态（只读）
sudo ufw status verbose

# 仅对指定私网放行（把 <private-subnet> 换成你的 LAN / 覆盖网络网段，例如 192.168.1.0/24 或 10.x 私网段）
sudo ufw allow from <private-subnet> to any port 8787 proto tcp comment 'mcp-prism mcp'
sudo ufw allow from <private-subnet> to any port 10950 proto tcp comment 'mcp-prism console'
```

- 若当前用户没有免密 `sudo`：把 `doctor` 输出的两条命令原样交给主机管理员/主人在本机执行，**不要**改 `0.0.0.0/0` 绕路；
- 也可用 `mcp-prism network set --preset localhost|lan|easytier|tailscale|all` 与
  `--allow-cidr <cidr>` 控制监听地址和来源白名单（改监听需 30 秒内确认，否则自动回滚）；
- 从另一台主机验证：
  ```bash
  curl -s http://<host>:8787/health
  curl -sI http://<host>:10950/ | head -n 1
  ```
- 如果暴露到公网，请在前面加 TLS 反向代理并确保 `MCP_PRISM_REQUIRE_CLIENT_KEY` 设为 `true`；admin 路由始终要求 admin 令牌。

---

## 6. systemd --user 服务与自更新

### 6.1 用户级服务（推荐，无需 root）

```bash
mkdir -p ~/.config/systemd/user
```

写入 `~/.config/systemd/user/mcp-prism.service`（把 `<PRISM_HOME>` 换成实际安装目录，例如 `/opt/mcp-prism`）：

```ini
[Unit]
Description=MCP Prism unified MCP gateway (user)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=<PRISM_HOME>
ExecStart=<PRISM_HOME>/mcp-prism serve
# stdio provider 依赖的解释器必须在 PATH 中，否则 spawn ENOENT
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin
Environment=HOME=%h
TimeoutStartSec=180
Restart=always
RestartSec=3
KillMode=control-group
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now mcp-prism
loginctl enable-linger "$USER"     # 关键：无需登录即可开机自启
systemctl --user status mcp-prism --no-pager
journalctl --user -u mcp-prism -f
```

> 系统级服务把同样的 `[Unit]/[Service]/[Install]` 写入
> `/etc/systemd/system/mcp-prism.service`（`WantedBy=multi-user.target`），使用绝对 `HOME`，
> 然后 `sudo systemctl daemon-reload && sudo systemctl enable --now mcp-prism`。
> 若使用 `install.sh` 自动部署，单元文件由脚本生成，仍可用 `systemctl --user cat mcp-prism` 查看。

### 6.2 自更新升级与回滚

```bash
# 只检查（默认动作），不改动二进制
mcp-prism update --check

# 下载 -> SHA-256 校验 -> 解包 -> 原子替换（保留 .prev）-> 尝试 systemctl --user try-restart
mcp-prism update --apply

# 镜像优先（失败再回退其他镜像/原始地址）
mcp-prism update --apply --mirror https://ghfast.top

# 回到上一版（恢复 <bin>.prev）
mcp-prism update --rollback
```

- 重启服务名默认 `mcp-prism.service`，可用 `MCP_PRISM_RESTART_SERVICE` 覆盖；
  未检测到 `systemd --user` 时只打印手工重启提示，不会自杀进程。
- 当前版本已是目标版本时 `--apply` 默认不重装，`--force` 可强制重装。
- 后台被动检查默认每 6 小时（`MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS` 默认 21600 秒，设为 `0` 关闭），只缓存状态供面板横幅；
  `MCP_PRISM_AUTO_UPDATE` 设为 `true` 才自动应用；`MCP_PRISM_UPDATE_DISABLED` 设为 `true` 完全关闭自更新。
- 镜像链默认 `https://ghfast.top`、`https://hk.gh-proxy.com`，可用 `MCP_PRISM_GH_MIRRORS` / `GH_MIRRORS` 覆盖；
  出站代理按 `MCP_PRISM_HTTPS_PROXY` → `HTTPS_PROXY` → `ALL_PROXY` 解析。
- 也支持面板 **Settings & Updates** 卡片或 `/api/v1/admin/update/{check,apply,rollback}`。

### 6.3 手工回退（无 `update` 可用时）

```bash
# 1) 停服务
systemctl --user stop mcp-prism

# 2) 恢复原二进制与配置（若曾备份）
cp -a <PRISM_HOME>/mcp-prism.bak.v<old> <PRISM_HOME>/mcp-prism
cp -a config/prism.bak-<timestamp> config/prism

# 3) 重启并验证
systemctl --user start mcp-prism
mcp-prism doctor
```

---

## 7. Next.js 15 Studio Console（内嵌面板）与 `/_next/static` 校验

`mcp-prism serve` 同进程监听 `MCP_PRISM_ADMIN_PORT`（默认 `10950`）。前端是 Next.js 15 静态导出
（`frontend/out/`），由 `rust-embed` 编进二进制，**生产环境不需要 Node.js**。

### 7.1 工作台

| 路由 | 工作台 |
|---|---|
| `/` | Overview & Quick Connect（KPI、Quick Connect 六客户端片段、健康条、更新横幅） |
| `/servers` | Servers & Tools（统一 stdio/remote/builtin 列表、Probe/Restart/Logs、Try-Tool 抽屉） |
| `/keys` | Access & Keys（令牌卡片、档位编辑、带宽容轮换、撤销、admin 令牌） |
| `/activity` | Activity & Cache（调用日志、缓存预热/失效、延迟迷你图） |
| `/settings` | Settings & Updates（更新、网络与可达性、`doctor` 防火墙提示、凭据保险箱、热重载、Stack 导出/导入） |

- 打开 `http://<host>:10950`：`/health`、`/` 与 `/_next/static/*` 等静态资源公开，用于渲染登录门；
  其余 `admin` API 与面板数据请求要求 admin 令牌（首次启动或 `mcp-prism token list --reveal` 获取）。
- `MCP_PRISM_ADMIN_PORT` 设为 `0` 可关闭面板监听；面板端口同时代理 `/api`、`/mcp`、`/metrics`（同源直调，无 CORS）。
- 暗/亮主题切换持久化在 `localStorage`；`⌘K` 打开命令面板；面板自带 token 仅存浏览器本地。

### 7.2 资源与路由自检（部署后必做）

```bash
# 1) 首页返回 200 且是 HTML
curl -sI http://127.0.0.1:10950/ | head -n 1

# 2) 提取首页引用的 Next.js 静态资源路径
curl -s http://127.0.0.1:10950/ | grep -o '/_next/static/[^"]*' | head -n 5

# 3) 逐个验证资源 200 且 MIME 正确（示例路径用上一步输出替换）
curl -sI http://127.0.0.1:10950/_next/static/<path-to-js>  | grep -iE '^HTTP/|content-type|cache-control'
curl -sI http://127.0.0.1:10950/_next/static/<path-to-css> | grep -iE '^HTTP/|content-type|cache-control'

# 4) 5 个工作台路由均可加载（SPA 回退/静态路由）
for p in / /servers /keys /activity /settings; do
  printf '%s -> ' "$p"; curl -s -o /dev/null -w '%{http_code}\n' "http://127.0.0.1:10950$p"
done
```

验收标准：5 个路由均 `200`，`/_next/static/*` 全部 `200`（无 404），JS 的 `Content-Type` 为
`application/javascript`、CSS 为 `text/css`，`/_next/static/*` 带
`Cache-Control: public, max-age=31536000, immutable`；浏览器控制台 0 报错、0 失败请求。

> 若首页 200 但 `/_next/static/*` 404：多为 `frontend/out/` 在编译期未生成或未重新编译二进制；
> 重新 `pnpm --dir frontend build` 后 `cargo build --release` 并重启。若是反向代理路径前缀问题，
> 确认代理把 `/_next/` 与 `/` 一并转发到 `10950`。

---

## 8. 智能网关（Smart Gateway）接入验证

```bash
# 1) 创建一枚 Smart client 令牌（置顶一个热工具）
mcp-prism token create --kind client --label verify-smart \
  --mode smart --pin pubmed__search

# 2) 生成客户端片段（也可用 --json 读取结构化结果）
mcp-prism connect cursor --host <host> --token-id <token-id>

# 3) 验证 /mcp 的 tools/list 只返回 4 个元工具 + pinned（不是全量 800+ 工具）
curl -s -X POST http://127.0.0.1:8787/mcp \
  -H 'content-type: application/json' \
  -H 'Authorization: Bearer <token>' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' \
  | python3 -c "import sys,json; d=json.load(sys.stdin); print([t['name'] for t in d['result']['tools']])"
```

预期看到 `prism_list_servers`、`prism_search_tools`、`prism_describe_tool`、`prism_call_tool`
以及置顶的 `pubmed__search`（≤ `max_direct_tools`）。再验证：

```bash
# smart 搜索与调用（ACL 只允许令牌 profile 内的 provider）
# - prism_search_tools(query="...") / prism_describe_tool(tool="...") / prism_call_tool(tool="...", arguments={...})

# 旧端点保持原名与行为（不经过 smart 元工具）
curl -s -X POST http://127.0.0.1:8787/mcp/pubmed \
  -H 'content-type: application/json' \
  -H 'Authorization: Bearer <token>' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

- `scoped`：`tools/list` 只出现 `allowed_providers` 的工具；
- `full`：与旧版 `/mcp` 一致；
- `allowed_providers` 在搜索、描述、调用三个环节都生效；未授权工具返回权限拒绝错误码 `-32003`。

---

## 9. 多机部署与升级（通用步骤，主机名占位）

> 适用于主/备两台或多台 agent 主机。把 `<host-a>`、`<host-b>` 换成主机名/地址占位；
> 所有操作串行执行、先备份、后切换，确保零数据丢失。

### 9.1 升级前备份（每台主机）

```bash
# 1) 记录当前版本与状态
mcp-prism --version || true
mcp-prism doctor --json > doctor.before.json

# 2) 备份二进制与运行态配置（保持 0600，不进入版本库）
cp -a <bin-path> <bin-path>.bak.v<old>
cp -a config/prism config/prism.bak-<timestamp>
chmod -R go-rwx config/prism.bak-<timestamp>
```

### 9.2 逐台升级（Host-A 先行，再 Host-B）

```bash
# Host-A（主主机）
mcp-prism update --check
mcp-prism update --apply
mcp-prism doctor
curl -s http://127.0.0.1:8787/health
# 验证 Studio Console：/、/_next/static/*、5 条路由
# 验证 /mcp smart（4 meta + pinned）与 /mcp/{id} legacy
# 确认既有 OpenClaw 容器/客户端仍为 healthy 且无 401/连接错误

# Host-B（备机 / 办公室主机）
# 方式 1：同一 Release 资产（GH Release 已发布后）mcp-prism update --apply
# 方式 2：离线复制对应平台二进制并原子替换（停服务 -> 替换 -> 启服务）
# 保留其 .env、config/prism/tokens.json、stdio/remote providers（不覆盖）
```

### 9.3 升级后验证清单（每台）

- `mcp-prism doctor` 无阻断性错误；provider 数量与升级前一致（除预期变更）；
- `http://127.0.0.1:8787/health` 与 `http://<host>:8787/health` 均 200；
- `http://127.0.0.1:10950` 与 `http://<host>:10950` 返回新 Studio Console，`/_next/static/*` 无 404；
- `/mcp` 的 smart 令牌返回 4 元工具 + pinned；`/mcp/{provider}` 旧端点行为不变；
- 客户端（含 `openclaw-*` 实例）保持健康，单端点 `/mcp` 连接可用且上下文工具数受控；
- 若防火墙拦截私网入口：按 §5 仅对 `<private-subnet>` 放行，并在报告中显著标出。
- 升级失败时：`mcp-prism update --rollback` 或按 §6.3 恢复 `.bak` 二进制与配置目录，重启后复跑 `doctor`。

---

## 10. 容器部署

```bash
docker compose up --build
```

镜像为多阶段构建：`node:22`（构建 Next.js 15 静态导出 `frontend/out/`）→ `rust`（`cargo`，编译期嵌入前端产物）
→ `bookworm-slim`（runner）。运行期不包含 Node。

相关文件：

- `Dockerfile`
- `docker-compose.yml`
- `nginx/nginx.conf`
- `prometheus/prometheus.yml`
- `prometheus/alerts.yml`

> 容器部署同样需要持久化 `config/prism/`（`tokens.json`、`stdio_providers.json`、`remote_providers.json`、`network.json`）
> 并保证 `0600`；provider 子进程所需的解释器与路径需在容器内可用，否则会 `spawn ENOENT`。

---

## 11. 验证与 Checkfix

部署/提交前至少执行：

```bash
cargo fmt --check
cargo check
CARGO_BUILD_JOBS=2 cargo test
CARGO_BUILD_JOBS=2 cargo clippy --all-targets -- -D warnings
pnpm --dir frontend build
python3 scripts/public_release_audit.py --strict
```

公开发布前 `public_release_audit.py --strict` 必须退出 0 并打印 `PASS: 0 hits`（扫描 HEAD 全量跟踪文件
与 `origin/main..HEAD` 的提交 message/diff；个人黑名单通过 `--extra-deny-file <仓外文件>` 传入）。

---

## 12. 故障排查

| 症状 | 可能原因 | 处置 |
|---|---|---|
| 面板 `:10950` 超时，本机 `127.0.0.1:10950` 正常 | 主机防火墙拦截私网/LAN | `mcp-prism doctor` 查看 firewall hints；仅对 `<private-subnet>` 放行 `10950`（§5） |
| 面板首页 200 但 `/_next/static/*` 404 | `frontend/out/` 未生成或二进制未重编 | 重新 `pnpm --dir frontend build` → `cargo build --release` → 重启 |
| 登录后仍 401/403 | 令牌不是 admin 或已撤销 | `mcp-prism token list --reveal`；丢失 admin 用 `mcp-prism token reset-admin`（不动 client 令牌） |
| provider 全部不可用 | 缺 key、路径错、代理模式错 | 检查 `/api/v1/providers`、`/api/v1/admin/env-status`、systemd `Environment=PATH=`、`MCP_PRISM_PROXY_MODE` |
| 某工具超时 | 上游慢于 `MCP_PRISM_REQUEST_TIMEOUT_MS` | 实测耗时后调大；stdio provider 可调 `MCP_PRISM_STDIO_TIMEOUT_MS` |
| 主上游慢/挂，但 fallback 未触发 | 上游返回 JSON-RPC 应用/ACL 错误（按设计不回退） | 看调用日志错误码；仅传输层/5xx 才触发 `fallback_url` |
| 主上游 IP/自签证书报错 | 未对 primary 开启 `danger_accept_invalid_certs` | 仅在该 remote provider 上设为 `true`；fallback 始终严格校验证书 |
| `update --apply` 报 SHA-256 mismatch | 下载被截断/镜像异常 | 现有二进制未动；重试或换 `--mirror`；检查代理 |
| `update` 提示 disabled | `MCP_PRISM_UPDATE_DISABLED` 为 `true` | 关闭该变量后重试 |
| `update --apply` 后服务未自动重启 | 无 `systemd --user` 或服务名不符 | 手工 `systemctl --user restart mcp-prism`；设置 `MCP_PRISM_RESTART_SERVICE` |
| 改 `.env` 不生效 | 进程环境已有同名变量 | 改 systemd `Environment=` 或重启 |
| 端口被占用 | 旧进程残留 | `pkill -x mcp-prism` 后重启（勿用 `pkill -f`，会误杀自身） |
