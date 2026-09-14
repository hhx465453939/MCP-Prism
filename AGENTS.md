# AGENTS.md — Codex Full-Stack Dev Environment

This project includes pre-installed Codex skills (`.codex/skills/`) covering the full development lifecycle.

## Available Skills

| Skill | Trigger Scenarios | Path |
|-------|-------------------|------|
| `api-first-modular` | Frontend/backend development, cross-layer task decomposition, API design | `.codex/skills/api-first-modular/` |
| `code-debugger` | Bug fixing, performance tuning, incremental development | `.codex/skills/code-debugger/` |
| `debug-ui` | Frontend UI debugging — styling, interaction, rendering issues | `.codex/skills/debug-ui/` |
| `ai-spec` | Natural language requirements → precise technical spec translation | `.codex/skills/ai-spec/` |
| `ralph` | Autonomous development loop driven by PRD | `.codex/skills/ralph/` |

## Core Rules

- **API-First**: Every backend feature must be encapsulated as an independent API package (Implement → Checkfix → Encapsulate → Expose API → Document API). Frontend only consumes APIs per documentation — no business logic in the frontend.
- **Layer-scoped debugging**: Identify the bug's owning layer before making changes. Never apply cross-layer workarounds.
- **Ordered cross-layer execution**: Backend first → API docs → frontend consumption → integration verification.

## 参考资源触发表（dev-host-init 注入 · 按需读取，不常驻）

| 任务触发 | 必须读取的参考 |
|---|---|
| 环境搭建、依赖、硬件容量、Conda、代理或语言选择 | `agent-reference/environment.md` |
| 图谱工具使用、CLI 不可用、Shell 或依赖构建故障 | `agent-reference/tooling.md` |
| 视觉/图表/配色风格、演示或平面设计 | `agent-reference/visualization.md` |
| 开发/领域偏好画像（问卷全量） | `agent-reference/preferences.md` |
