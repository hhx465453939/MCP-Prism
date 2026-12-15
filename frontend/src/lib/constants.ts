export const DEFAULT_HOST = '127.0.0.1'
export const DEFAULT_GATEWAY_PORT = 8787

export const THEME_STORAGE_KEY = 'prism_theme'
export const COMMAND_PALETTE_SHORTCUT = '⌘K'

export type ExposureTone = 'accent' | 'degraded' | 'neutral'

export interface ExposureMeta {
  label: string
  badge: string
  tone: ExposureTone
  description: string
}

export const EXPOSURE_META: Record<string, ExposureMeta> = {
  smart: {
    label: 'Smart',
    badge: 'Smart 4-Tool',
    tone: 'accent',
    description:
      'Exposes 4 compact meta-tools (prism_list_servers, prism_search_tools, prism_describe_tool, prism_call_tool) plus pinned hot tools. Best for large catalogs.',
  },
  scoped: {
    label: 'Scoped',
    badge: 'Scoped',
    tone: 'degraded',
    description: 'Exposes only the tools from the selected servers directly, with no meta-tool layer.',
  },
  full: {
    label: 'Full',
    badge: 'Full',
    tone: 'neutral',
    description: 'Exposes every allowed tool directly on /mcp — the legacy passthrough behaviour.',
  },
}

export function exposureMeta(mode: string | null | undefined): ExposureMeta {
  const key = (mode ?? 'full').toLowerCase()
  return EXPOSURE_META[key] ?? EXPOSURE_META.full!
}

export const EXPOSURE_OPTIONS: Array<{ value: 'smart' | 'scoped' | 'full'; label: string; description: string }> = [
  { value: 'smart', label: 'Smart 4-Tool', description: EXPOSURE_META.smart!.description },
  { value: 'scoped', label: 'Scoped', description: EXPOSURE_META.scoped!.description },
  { value: 'full', label: 'Full', description: EXPOSURE_META.full!.description },
]

export interface ClientTabDef {
  id: string
  label: string
  key: string
  altKey?: string
}

export const CLIENT_TABS: ClientTabDef[] = [
  { id: 'openclaw', label: 'OpenClaw', key: 'openclaw-mcporter', altKey: 'openclaw-json' },
  { id: 'claude-code', label: 'Claude Code', key: 'claude-code' },
  { id: 'cursor', label: 'Cursor', key: 'cursor' },
  { id: 'codex', label: 'Codex', key: 'codex' },
  { id: 'cherry-studio', label: 'Cherry Studio', key: 'cherry-studio' },
  { id: 'antigravity', label: 'Antigravity', key: 'antigravity' },
]

export const GRACE_OPTIONS: Array<{ label: string; value: number }> = [
  { label: 'Immediate (0s)', value: 0 },
  { label: '1 minute', value: 60 },
  { label: '5 minutes', value: 300 },
  { label: '30 minutes', value: 1800 },
]

export const MIRROR_PRESETS: string[] = [
  'https://ghfast.top',
  'https://gh-proxy.com',
  'https://ghproxy.net',
  'https://mirror.ghproxy.com',
]

export const NETWORK_PRESETS: Array<{ value: string; label: string; hint: string }> = [
  { value: 'localhost', label: 'Localhost only', hint: 'Bind 127.0.0.1 only. Zero external exposure; local containers still connect.' },
  { value: 'lan', label: 'Local + LAN', hint: 'Loopback plus LAN interfaces.' },
  { value: 'easytier', label: 'Local + EasyTier', hint: 'Loopback plus the EasyTier mesh interface.' },
  { value: 'tailscale', label: 'Local + Tailscale', hint: 'Loopback plus the Tailscale interface.' },
  { value: 'all', label: 'All interfaces (0.0.0.0)', hint: 'Listen on every interface. Pair with the source allowlist.' },
]

export const STACK_IMPORT_HINT = 'Import preview only — apply via CLI'

export const STACK_CLI_HINTS: Array<{ label: string; command: string }> = [
  { label: 'Backup stack', command: 'mcp-prism stack backup --out ./prism-stack' },
  { label: 'Restore stack', command: 'mcp-prism stack restore ./prism-stack' },
  { label: 'Inspect stack', command: 'mcp-prism stack inspect' },
  { label: 'Export container build', command: 'mcp-prism stack export-docker --out ./prism-container' },
]
