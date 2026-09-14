# 本机环境画像（agent-reference/environment.md · 项目级）

> 由 dev-host-init 探测生成（2026-09-14），属参考型数据：命中「环境搭建、依赖、硬件容量、Conda、代理或语言选择」任务时读取，不常驻注入。

## 宿主机硬件环境

- **OS**: Windows 11 Pro 10.0.26200 (AMD64)
- **主开发根目录（DEV_ROOT）**: `E:/Development`
- **CPU**: 12th Gen Intel(R) Core(TM) i3-12100 (4C/8T)
- **RAM**: 32 GB
- **Swap**: 5 GB
- **GPU**: OrayIddDriver Device（无独立计算 GPU）
- **存储**: C: 194G(空43G) + D: 931G(空294G) + E: 759G(空402G)
- **注意**: 2026 dev-host-init 实测探测（host-scan）

## 工具链实况（2026-09-14 探测）

| 类别 | 项目 | 版本 | 状态 |
|---|---|---|---|
| 包管理 | pnpm | 10.15.1 | ✅ 已装（npm 10.9.3 / 无 yarn / 无 bun） |
| 包管理 | uv | 0.10.2 | ✅ 已装（conda 23.11 / pip 23.3.1 亦可） |
| 运行时 | node | 22.19.0 | ✅ 已装 |
| 运行时 | python | 3.11.5 | ✅ 已装 |
| 运行时 | dotnet | 9.0.306 | ✅ 已装 |
| 运行时 | **rust / cargo / rustup** | — | ⚠️ **未安装**（MCP-Prism 组 build 必需） |
| 容器 | docker | — | ⚠️ 未安装（容器部署验证受阻） |
| scm | git | 2.43.0.windows.1 | ✅ |
| scm | gh | present | ✅（未 auth login） |
| 搜索 | rg | present | ✅ |
| 代理 | Clash | 127.0.0.1:7897 开放 | ✅ 已运行（HTTP/SOCKS5 混合） |
| 图谱 | codebase-memory-mcp | CLI 可用 + MCP 已配置 | ✅ |

## 开发工具部署计划（缺口 → 一键命令）

- **Rust（MCP-Prism 编译/测试必需，写 CHG 后立即装）**：
  ```powershell
  winget install Rustlang.Rustup
  rustup default stable
  cargo --version   # 验证
  ```
  > 装完 cargo 后 `cd E:/Development/MCP-Prism && cargo check` 应通过；Cargo.lock 已 pin（edition 2024 / rust 1.92+）。
- **Docker（容器部署可选，本机未装；可不装，本地直跑 cargo run 亦可）**：
  ```powershell
  winget install Docker.DockerDesktop
  ```
  > 需求确认后再装；非面板 CHG 阻塞项。

## 三平台路径速查（注入体系写入目标；本项目级不部署 pi 全局件）

| 产物 | 位置 |
|---|---|
| 规则主文档镜像 | `./CLAUDE.md` / `./AGENTS.md` / `./GEMINI.md`（各自平台 skill 套件说明 + 参考触发表） |
| 外置参考目录 | `./agent-reference/`（environment / tooling / preferences / visualization，均触发式读取） |
| 本文件 | `environment.md` |

> Windows 注意：PowerShell 会话显式 `chcp 65001` 或 `[Console]::OutputEncoding = UTF8` 避免中文乱码写入；源码统一 UTF-8 无 BOM。

## 网络代理

- 出口代理（Clash，2026-09-13 实测连通）：HTTP/SOCKS5 混合 `127.0.0.1:7897`
- `MCP_PRISM_PROXY_MODE=system` 时服务自动继承系统代理；`custom` 模式可用 `MCP_PRISM_HTTP_PROXY/HTTPS_PROXY/ALL_PROXY/NO_PROXY` 显式指定（见 `.env.example`）
- git 代理：
  ```bash
  git config --global http.proxy http://127.0.0.1:7897
  git config --global https.proxy http://127.0.0.1:7897
  ```

## 环境速查（conda env / uv python）

```
conda: base, R430, R432, fast-GPT-analyzer, openBB, pyscenic, python3.11, qlib, r-4.3, visualization
uv python: cpython-3.15.0a5-windows-x86_64-none, cpython-3.14.3, cpython-3.14.3+freethreaded,
           cpython-3.13.12, cpython-3.13.7, cpython-3.12.12, cpython-3.11.14
```

## 网络拓扑（项目级 · 2026-09-14 实测）

- 未探测到公网入口（无 VPS/FRP/nginx 隧道）。MCP-Prism 按内网部署：`127.0.0.1:8787`（MCP 服务）+ 面板 `127.0.0.1:10950`（CHG-2026-09-14-admin-console 新增）。
- 禁止硬编码公网 IP/域名/端口；新服务公网暴露唯一姿势：本机内网监听 → 经用户既有 FRP/SSH 隧道转发。