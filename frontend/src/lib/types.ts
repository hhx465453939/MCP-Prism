// Shared wire-format types for the MCP Prism Admin REST plane (/api/v1/admin/*).
// Every field that the backend may add later is optional/tolerant so the
// console never hard-crashes on a schema addition.

export type ExposureMode = 'smart' | 'scoped' | 'full' | string

export interface TokenProfile {
  exposure_mode: ExposureMode
  allowed_providers: string[] | null
  pinned_tools: string[]
  max_direct_tools: number
  rate_limit_rpm: number | null
}

export interface TokenInfo {
  id: string
  label: string
  kind: 'admin' | 'client' | string
  token_masked: string
  created_at: string
  revoked: boolean
  last_used_at: string | null
  grace_until: string | null
  profile: TokenProfile
}

export interface IssuedToken {
  id: string
  label: string
  kind: string
  created_at: string
  /** Plaintext token — present only in the create / rotate response. */
  token: string
  grace_seconds?: number
  profile?: Partial<TokenProfile> | null
}

export interface SessionInfo {
  authenticated: boolean
  kind: 'admin' | 'client' | null
  label: string | null
  require_client_key: boolean
}

export interface Overview {
  version: string
  host: string
  port: number
  admin_port: number
  routing_mode: string
  proxy_mode: string
  redis_enabled: boolean
  memory_cache_enabled: boolean
  require_client_key: boolean
  providers_total: number
  providers_available: number
  stdio_total: number
  stdio_online: number
  sse_sessions: number
}

export interface ServerInfo {
  id: string
  kind: 'stdio' | 'remote' | 'builtin' | string
  title?: string | null
  category?: string | null
  enabled?: boolean
  online: boolean
  tool_count: number
  latency_ms?: number | null
  transport?: string | null
  error_summary?: string | null
  url?: string | null
  command?: string | null
  args?: string[] | null
  cwd?: string | null
  env?: Record<string, string> | null
  headers?: Record<string, string> | null
  rpm?: number | null
}

export interface ToolDef {
  name: string
  description?: string
  inputSchema?: unknown
  origin?: string
}

export interface TryToolResult {
  ok: boolean
  duration_ms: number
  result?: unknown
  error?: string | null
}

export interface ProbeResult {
  ok: boolean
  tool_count?: number
  latency_ms?: number
  error?: string | null
  stderr_tail?: string[] | null
}

export interface LogsPayload {
  lines?: string[]
  logs?: string[]
  [key: string]: unknown
}

export interface CallRow {
  at: string
  token_label: string
  method: string
  target: string
  duration_ms: number
  ok: boolean
  error?: string | null
}

export interface KeyRecord {
  client_id: string
  issued_at: string
  expires_at: string
}

export interface CacheState {
  memory_cache_enabled: boolean
  redis_enabled: boolean
  redis_url_shadowed: boolean
}

export interface UnifiedSearchOptions {
  limit?: number
  language?: string
  region?: string
  time_range?: string | { start: string; end: string }
  include_raw_content?: boolean
  operation?: string
  provider_hints?: string[]
}

export interface UnifiedSearchRequest {
  query: string
  search_type?: string
  options?: UnifiedSearchOptions
  client_id?: string
}

export interface PrewarmOutcome {
  status: 'ok' | 'error' | string
  key?: string
  error?: string
}

export interface NetInterface {
  name: string
  ip: string
  kind: 'loopback' | 'easytier' | 'tailscale' | 'lan' | 'docker' | 'other' | string
}

export interface NetworkConfig {
  preset: string
  bind_addresses: string[]
  admin_bind_addresses: string[]
  ip_allowlist_enabled: boolean
  allowed_cidrs: string[]
  allow_localhost_always?: boolean
}

export interface NetworkPayload {
  config: NetworkConfig
  effective_bind: string[]
  effective_admin_bind: string[]
  interfaces: NetInterface[]
  pending: {
    deadline_epoch: number
    rollback_preset: string
  } | null
}

export interface DoctorCheck {
  id?: string
  status: 'ok' | 'warn' | 'error' | string
  title?: string
  detail?: string
}

export interface DoctorReport {
  ok: boolean
  version: string
  host: string
  mcp_port: number
  admin_port: number
  checks: DoctorCheck[]
  firewall: {
    detected: boolean
    active: boolean
    hints: string[]
  }
  providers: {
    total: number
    available: number
    stdio_total: number
    stdio_online: number
  }
  listeners: Array<{ address: string; port: number; listening: boolean }>
}

export interface EnvKeyStatus {
  key: string
  configured: boolean
  masked_preview?: string | null
  source?: string | null
}

export interface UpdateStatus {
  current_version: string
  latest_version: string | null
  update_available: boolean
  release_notes?: string | null
  release_url?: string | null
  checked_at?: string | null
  last_error?: string | null
  binary_path?: string | null
  can_rollback?: boolean
  auto_update?: boolean
}

export interface UpdateApplyResult {
  ok: boolean
  from?: string
  to?: string
  message?: string
  restarting?: boolean
}

export interface UpdateRollbackResult {
  ok: boolean
  message?: string
}

export interface ConnectSnippet {
  label?: string
  file?: string
  snippet: string
}

export interface ConnectSnippets {
  token_id?: string | null
  base_url: string
  mode?: string
  clients: Record<string, ConnectSnippet>
}

export interface StackEntry {
  id?: string
  kind?: string
  enabled?: boolean
  has_secret_env?: boolean
  container_paths?: unknown
  deploy_kind?: string
  [key: string]: unknown
}

export interface StackPayload {
  entries: StackEntry[]
  command_hints?: {
    inspect?: string
    export_docker?: string
    backup?: string
    [key: string]: string | undefined
  }
}

export interface ConfigSnapshot {
  host?: string
  port?: number
  admin_port?: number
  require_client_key?: boolean
  routing_mode?: string
  proxy_mode?: string
  redis_enabled?: boolean
  metrics_enabled?: boolean
  providers?: Array<{
    id?: string
    title?: string
    available?: boolean
    [key: string]: unknown
  }>
  [key: string]: unknown
}

export interface HealthResponse {
  status?: string
  version?: string
  [key: string]: unknown
}

export interface ConfigReloadResult {
  status?: string
  hot?: boolean
  error?: string
  [key: string]: unknown
}

export interface WrappedKey {
  client_id: string
  issued_at: string
  expires_at: string
}

export interface WrappedKeyToken {
  token: string
  revoked_signature?: string
}
