// Display formatters. Everything is deterministic on the client (no locale
// surprises) and uses local time for timestamps shown in tables.

const pad = (value: number): string => String(value).padStart(2, '0')

export function parseDate(value: string | null | undefined): Date | null {
  if (!value) return null
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? null : date
}

/** `YYYY-MM-DD HH:mm:ss` in the viewer's local timezone. */
export function formatDateTime(value: string | null | undefined): string {
  const date = parseDate(value)
  if (!date) return value ? String(value) : '—'
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

/** `HH:mm:ss` in local time (compact for the call log). */
export function formatClock(value: string | null | undefined): string {
  const date = parseDate(value)
  if (!date) return value ? String(value).slice(11, 19) || String(value) : '—'
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

export function formatShortDateTime(value: string | null | undefined): string {
  const date = parseDate(value)
  if (!date) return value ? String(value) : '—'
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export function formatRelative(value: string | null | undefined): string {
  const date = parseDate(value)
  if (!date) return value ? String(value) : '—'
  const diffSeconds = Math.round((Date.now() - date.getTime()) / 1000)
  if (diffSeconds < 5) return 'just now'
  if (diffSeconds < 60) return `${diffSeconds}s ago`
  const diffMinutes = Math.round(diffSeconds / 60)
  if (diffMinutes < 60) return `${diffMinutes}m ago`
  const diffHours = Math.round(diffMinutes / 60)
  if (diffHours < 24) return `${diffHours}h ago`
  const diffDays = Math.round(diffHours / 24)
  if (diffDays < 14) return `${diffDays}d ago`
  return formatShortDateTime(value)
}

export function formatNumber(value: number): string {
  if (!Number.isFinite(value)) return '—'
  return new Intl.NumberFormat('en-US').format(value)
}

export function formatPercent(value: number | null | undefined, digits = 1): string {
  if (value == null || !Number.isFinite(value)) return '—'
  return `${(value * 100).toFixed(digits)}%`
}

export function formatMs(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return '—'
  if (value < 1000) return `${Math.round(value)} ms`
  return `${(value / 1000).toFixed(value < 10_000 ? 2 : 1)} s`
}

export function formatCompactMs(value: number): string {
  if (!Number.isFinite(value)) return '—'
  if (value < 1000) return `${Math.round(value)}ms`
  return `${(value / 1000).toFixed(1)}s`
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '—'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
}

export function formatDurationSeconds(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds))
  const minutes = Math.floor(safe / 60)
  const remainder = safe % 60
  if (minutes === 0) return `${remainder}s`
  return `${minutes}m ${pad(remainder)}s`
}

/** `v0.2.0` for `0.2.0` or `v0.2.0`; em-dash when unknown. */
export function formatVersion(value: string | null | undefined): string {
  if (!value) return '—'
  const trimmed = String(value).trim()
  if (!trimmed) return '—'
  return trimmed.startsWith('v') || trimmed.startsWith('V') ? trimmed : `v${trimmed}`
}

export function truncate(value: string, max = 80): string {
  if (value.length <= max) return value
  return `${value.slice(0, Math.max(0, max - 1))}…`
}
