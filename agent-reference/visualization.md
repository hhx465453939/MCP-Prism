# 视觉与配色基线（agent-reference/visualization.md）

> 生成时间：2026-09-14 | 来源：dev-host-init Q3 问卷 → 预设「工程冷静 · 深海蓝灰」
> 适用范围：**MCP-Prism 管理面板（CHG-2026-09-14-admin-console）** 及本仓库后续视觉任务。❌ 不套用他域风格；用户后续可手调本文件。

## 风格定位

- **基调**：工程冷静（Engineering Calm）· 深海蓝灰
- **语义**：低饱和蓝灰打底 + 冷色强调（青/蓝），克制、专业、信息密度高。适合长期盯屏的运维/配置/监控面板。
- **品牌锚点**：MCP-Prism「棱镜折射光谱」意象（README 设计哲学）——一束光进入棱镜折射为多谱信息。面板可借用「单一入口、多谱系输出」的结构隐喻：顶部单一状态栏（棱镜入口），下方按能力域/Provider 分谱列示。

## 色板（Design Tokens）

### 核心 Span（命名色）

| Token | Hex | 用途 |
|---|---|---|
| `--bg-base` | `#0F1B26` | 页面底色（近黑深海蓝） |
| `--bg-raise` | `#172633` | 卡片/面板底色，比 base 提一档 |
| `--bg-inset` | `#0B141C` | 输入框/表格 inset 底色 |
| `--border-soft` | `#24384A` | 常规描边 |
| `--text-primary` | `#E4EEF5` | 主文字（冷白偏蓝） |
| `--text-secondary` | `#93A7B8` | 次要文字 |
| `--text-muted` | `#5C7285` | 弱化/维度标签 |
| `--accent` | `#4DA3FF` | 主强调（棱镜蓝）——按钮/激活/链接/焦点 |
| `--accent-soft` | `#1E3A5A` | 强调弱化底（选中态、hover 底） |
| `--info` | `#4DA3FF` | 信息/运行 |
| `--success` | `#35C28A` | 可用/健康/成功 |
| `--warning` | `#E3A63D` | 告警/降级/部分可用 |
| `--danger` | `#E05E4F` | 错误/不可用/撤销确认 |
| `--spectrum-1..7` | 见下 | Provider 能力域/分类着色（可辨识但不刺眼） |

### 光谱渐次强调（用于能力域/Provider 分类标记点）

棱镜折射 → 7 色谱，降饱和使长期盯屏不疲劳：

```
光谱1  #4DA3FF（蓝）    → search
光谱2  #56B6C2（青）    → finance
光谱3  #46C0A8（绿青）  → academic
光谱4  #9DBE4B（黄绿）  → government
光谱5  #E3A63D（金）    → news
光谱6  #D4772F（橙）    → company/patent
光谱7  #A45CC2（紫）    → maps
```

### 语义渐变（用于数值/状态条）

- 成功→告警→危险：`#35C28A → #E3A63D → #E05E4F`
- 冷→热（延迟/负载）：`#4DA3FF → #A45CC2 → #E05E4F`

## 排版与材质

- 字体：系统 UI 栈（`-apple-system, "Segoe UI", "Microsoft YaHei", sans-serif`），数字用 tabular-nums（等宽数字对齐表格/指标）。
- 圆角：6px（控件）/ 10px（卡片）；描边 `1px var(--border-soft)`；卡片 `background: var(--bg-raise)` + 极轻投影（不可见为宜，深色面板以描边分层为主）。
- 焦点态：`outline: 2px solid var(--accent-soft)`。

## 组件要点（面板专用）

- **顶栏（棱镜入口）**：左品牌（Logo 光谱 + 「MCP Prism · 管理台」），右运行态（路由模式 / 代理模式 / Redis 状态 / 全局刷新）。
- **状态卡（数字）**：图标 + 数字集群 + 变化方向；数字用 tabular-nums。
- **Provider 表格**：行 hover `#1B2F40`；可用性徽标（`成功/告警/危险` 色点 + 文字）；`requires_api_key` 缺失但该 Provider 可用的用「无 Key 公共源」灰标。
- **工具透传树**：stdio 工具以 `provider__tool` 前缀分组折叠；透传与内置来源用不同描边（内置 `--accent-soft` 底、透传 `transparent`）。
- **告警/危险操作**（撤销 key、重载配置）：二次确认弹层；危险按钮 `--danger`。

## 明暗双主题约束（dev-host-init 尾部要求）

面板深色为主，同时支持系统浅色（`prefers-color-scheme: light`）：浅色下 `--bg-base`→`#F3F6F9`、`--bg-raise`→`#FFFFFF`、`--text-primary`→`#0F1B26`、`--text-muted`→`#5C7285` 等反转，强调色不变，保证对比度 ≥ 4.5:1 的 AA 线上标准。