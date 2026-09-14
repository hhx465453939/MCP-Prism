# 开发与领域偏好画像（agent-reference/preferences.md · 项目级）

> 由 dev-host-init 问卷生成（2026-09-14）。完整问卷回显 + 常驻摘要两条线。

## 问卷回显（2026-09-14 会话）

| 组 | 选择/回显 | 说明 |
|---|---|---|
| Q1 作用域 | **项目级**（写入本仓库） | `./agent-reference/` + 三平台规则镜像追加触发表；不部署 pi 全局件 |
| Q2 注入规格 | **经济·分层** | 行为规则不重复全局全量；环境/偏好/视觉外置 `agent-reference/` 触发式读取 |
| Q3 美术/视觉 | **工程冷静 · 深海蓝灰** | 低饱和蓝灰 + 冷强调，克制专业；**写入 `visualization.md`**，作为 MCP-Prism 管理面板（CHG-2026-09-14-admin-console）美术基线 |
| Q4 工具部署 | 见 environment.md「开发工具部署计划」 | Rust 装（winget）、docker 可缓 |
| Q5 部署/配置偏好 | 本地直连（未用远程跳板/容器，docker 未装可缓） | 与全局画像一致 |

## 领域路线图与日常任务（取自全局画像，项目相关节选）

- **主力语言**：Python + Node.js/TypeScript + Rust；Node 用 **pnpm**、Python 用 uv、Rust 用 cargo。
- **开发/全栈**：API-First 三层分离（Frontend / BFF / Backend API Package）；本仓库强制 5 步闭环（Implement → Checkfix → Encapsulate → Expose API → Document API）。
- **跨层任务分解**：后端先 → API 文档 → 前端消费 → 集成验证（项目 CLAUDE.md 规则 3）。
- **部署风格**：本地直连；纯 Rust 项目保持单二进制部署偏好（面板前端构建产物 embed，不引入独立 Node 服务）。

## 常驻摘要（供注入正文回填）

- 主力语言：Python + Node.js/TypeScript + R（生信出图）；包管理 pnpm/uv/cargo。
- 路径约定：开发在 `E:/Development`。
- 视觉风格（2026-09-14 已定）：工程冷静·深海蓝灰 —— 命中本仓库视觉任务按 `visualization.md` 执行，不套用他域风格。