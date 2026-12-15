// Typed accessors for every Admin REST endpoint used by the Studio. Each
// function normalizes the payload so the UI tolerates missing/newer fields
// from the gateway. No business logic lives here — the backend is the source
// of truth; this is purely wire-shape tolerance.

import { apiDelete, apiGet, apiPatch, apiPost, apiPut, apiText } from './api'
import { parseMetricsText, type MetricsSummary } from './metrics'
import type {
  CacheState,
  CallRow,
  ConfigReloadResult,
  ConfigSnapshot,
  ConnectSnippet,
  ConnectSnippets,
  DoctorCheck,
  DoctorReport,
  EnvKeyStatus,
  IssuedToken,
  KeyRecord,
  LogsPayload,
  NetInterface,
  NetworkPayload,
  Overview,
  PrewarmOutcome,
  ProbeResult,
  ServerInfo,
  StackEntry,
  StackPayload,
  TokenInfo,
  TokenProfile,
  ToolDef,
  TryToolResult,
  UpdateApplyResult,
  UpdateRollbackResult,
  UpdateStatus,
  WrappedKeyToken,
} from './types'
import {
  asBoolean,
  asNullableNumber,
  asNullableString,
  asNumber,
  asString,
  asStringArray,
  isRecord,
} from './utils'

const BASE = '/api/v1/admin'

// ---------------------------------------------------------------------------
// Normalizers
// ---------------------------------------------------------------------------

export function normalizeProfile(raw: unknown): TokenProfile {
  const record = isRecord(raw) ? raw : {}
  const allowed = Array.isArray(record.allowed_providers)
    ? asStringArray(record.allowed_providers)
    : null
  return {
    exposure_mode: asString(record.exposure_mode, 'full') || 'full',
    allowed_providers: allowed,
    pinned_tools: asStringArray(record.pinned_tools),
    max_direct_tools: asNumber(record.max_direct_tools, 16),
    rate_limit_rpm: asNullableNumber(record.rate_limit_rpm),
  }
}

export function normalizeToken(raw: unknown): TokenInfo {
  const record = isRecord(raw) ? raw : {}
  const profileSource = isRecord(record.profile) ? record.profile : record
  return {
    id: asString(record.id, 'unknown'),
    label: asString(record.label, 'unnamed'),
    kind: asString(record.kind, 'client'),
    token_masked: asString(record.token_masked, asString(record.masked, '—')),
    created_at: asString(record.created_at, ''),
    revoked: asBoolean(record.revoked),
    last_used_at: asNullableString(record.last_used_at),
    grace_until: asNullableString(record.grace_until),
    profile: normalizeProfile(profileSource),
  }
}

export function normalizeServer(raw: unknown): ServerInfo {
  const record = isRecord(raw) ? raw : {}
  const id = asString(record.id, 'unknown')
  const kind = asString(record.kind, 'stdio')
  const env = isRecord(record.env)
    ? Object.fromEntries(Object.entries(record.env).map(([k, v]) => [k, String(v)]))
    : null
  const headers = isRecord(record.headers)
    ? Object.fromEntries(Object.entries(record.headers).map(([k, v]) => [k, String(v)]))
    : null
  return {
    id,
    kind,
    title: asNullableString(record.title) ?? id,
    category: asNullableString(record.category),
    enabled: asBoolean(record.enabled, true),
    online: asBoolean(record.online, false),
    tool_count: asNumber(record.tool_count, 0),
    latency_ms: asNullableNumber(record.latency_ms),
    transport: asNullableString(record.transport) ?? (kind === 'remote' ? 'http' : kind),
    error_summary: asNullableString(record.error_summary),
    url: asNullableString(record.url),
    command: asNullableString(record.command),
    args: Array.isArray(record.args) ? asStringArray(record.args) : null,
    cwd: asNullableString(record.cwd),
    env,
    headers,
    rpm: asNullableNumber(record.rpm),
  }
}

export function normalizeTool(raw: unknown): ToolDef | null {
  if (!isRecord(raw)) return null
  const name = asString(raw.name)
  if (!name) return null
  const schema = raw.inputSchema !== undefined ? raw.inputSchema : raw.input_schema
  return {
    name,
    description: asString(raw.description, ''),
    inputSchema: schema ?? null,
    origin: asString(raw.origin, ''),
  }
}

function normalizeInterfaces(raw: unknown): NetInterface[] {
  const list = Array.isArray(raw)
    ? raw
    : isRecord(raw) && Array.isArray(raw.interfaces)
      ? raw.interfaces
      : []
  const out: NetInterface[] = []
  for (const item of list) {
    if (!isRecord(item)) continue
    const ip = asString(item.ip)
    if (!ip) continue
    out.push({
      name: asString(item.name, ip),
      ip,
      kind: asString(item.kind, 'other'),
    })
  }
  return out
}

function normalizeUpdateStatus(raw: unknown): UpdateStatus {
  const record = isRecord(raw) ? raw : {}
  return {
    current_version: asString(record.current_version, '0.0.0'),
    latest_version: asNullableString(record.latest_version),
    update_available: asBoolean(record.update_available),
    release_notes: asNullableString(record.release_notes),
    release_url: asNullableString(record.release_url),
    checked_at: asNullableString(record.checked_at),
    last_error: asNullableString(record.last_error),
    binary_path: asNullableString(record.binary_path),
    can_rollback: asBoolean(record.can_rollback),
    auto_update: asBoolean(record.auto_update),
  }
}

function normalizeIssuedToken(raw: unknown): IssuedToken {
  const record = isRecord(raw) ? raw : {}
  const token = asString(record.token)
  if (!token) {
    throw new Error('Gateway response did not include the plaintext token')
  }
  return {
    id: asString(record.id, 'unknown'),
    label: asString(record.label, 'unnamed'),
    kind: asString(record.kind, 'client'),
    created_at: asString(record.created_at, ''),
    token,
    grace_seconds: asNullableNumber(record.grace_seconds) ?? undefined,
    profile: isRecord(record.profile) ? normalizeProfile(record.profile) : null,
  }
}

// ---------------------------------------------------------------------------
// Read endpoints
// ---------------------------------------------------------------------------

export async function getOverview(): Promise<Overview> {
  const record: Record<string, unknown> = await apiGet<Record<string, unknown>>(`${BASE}/overview`)
  return {
    version: asString(record.version, '0.0.0'),
    host: asString(record.host, '127.0.0.1'),
    port: asNumber(record.port, 8787),
    admin_port: asNumber(record.admin_port, 10950),
    routing_mode: asString(record.routing_mode, '—'),
    proxy_mode: asString(record.proxy_mode, '—'),
    redis_enabled: asBoolean(record.redis_enabled),
    memory_cache_enabled: asBoolean(record.memory_cache_enabled),
    require_client_key: asBoolean(record.require_client_key),
    providers_total: asNumber(record.providers_total),
    providers_available: asNumber(record.providers_available),
    stdio_total: asNumber(record.stdio_total),
    stdio_online: asNumber(record.stdio_online),
    sse_sessions: asNumber(record.sse_sessions),
  }
}

export async function getServers(): Promise<ServerInfo[]> {
  const raw = await apiGet<unknown>(`${BASE}/servers`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.servers) ? raw.servers : []
  return list.map(normalizeServer).filter((server) => server.id !== 'unknown')
}

export async function getTokens(): Promise<TokenInfo[]> {
  const raw = await apiGet<unknown>(`${BASE}/tokens`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.tokens) ? raw.tokens : []
  return list.map(normalizeToken).filter((token) => token.id !== 'unknown')
}

export async function getInterfaces(): Promise<NetInterface[]> {
  return normalizeInterfaces(await apiGet<unknown>(`${BASE}/network/interfaces`))
}

export async function getUpdateStatus(): Promise<UpdateStatus> {
  return normalizeUpdateStatus(await apiGet<unknown>(`${BASE}/update/status`))
}

export async function getCalls(limit = 200): Promise<CallRow[]> {
  const raw = await apiGet<unknown>(`${BASE}/calls?limit=${limit}`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.calls) ? raw.calls : []
  const out: CallRow[] = []
  for (const item of list) {
    if (!isRecord(item)) continue
    out.push({
      at: asString(item.at),
      token_label: asString(item.token_label, 'anonymous'),
      method: asString(item.method),
      target: asString(item.target),
      duration_ms: asNumber(item.duration_ms),
      ok: asBoolean(item.ok, true),
      error: asNullableString(item.error),
    })
  }
  return out
}

export async function getMetricsSummary(): Promise<MetricsSummary> {
  const text = await apiText(`${BASE}/metrics`)
  return parseMetricsText(text)
}

export async function getCacheState(): Promise<CacheState> {
  const record: Record<string, unknown> = await apiGet<Record<string, unknown>>(`${BASE}/cache`)
  return {
    memory_cache_enabled: asBoolean(record.memory_cache_enabled),
    redis_enabled: asBoolean(record.redis_enabled),
    redis_url_shadowed: asBoolean(record.redis_url_shadowed),
  }
}

export async function getConfigSnapshot(): Promise<ConfigSnapshot> {
  const raw = await apiGet<unknown>(`${BASE}/config`)
  return isRecord(raw) ? (raw as ConfigSnapshot) : {}
}

export async function getEnvStatus(): Promise<EnvKeyStatus[]> {
  const raw = await apiGet<unknown>(`${BASE}/env-status`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.keys) ? raw.keys : []
  const out: EnvKeyStatus[] = []
  for (const item of list) {
    if (!isRecord(item)) continue
    const key = asString(item.key)
    if (!key) continue
    out.push({
      key,
      configured: asBoolean(item.configured),
      masked_preview: asNullableString(item.masked_preview),
      source: asNullableString(item.source),
    })
  }
  return out
}

export async function getDoctor(): Promise<DoctorReport> {
  const record: Record<string, unknown> = await apiGet<Record<string, unknown>>(`${BASE}/doctor`)
  const checksRaw = Array.isArray(record.checks) ? record.checks : []
  const checks: DoctorCheck[] = []
  for (const item of checksRaw) {
    if (!isRecord(item)) continue
    checks.push({
      id: asNullableString(item.id) ?? undefined,
      status: asString(item.status, 'warn'),
      title: asNullableString(item.title) ?? undefined,
      detail: asNullableString(item.detail) ?? undefined,
    })
  }
  const firewall = isRecord(record.firewall) ? record.firewall : {}
  const providers = isRecord(record.providers) ? record.providers : {}
  const listenersRaw = Array.isArray(record.listeners) ? record.listeners : []
  const listeners = listenersRaw
    .filter(isRecord)
    .map((item) => ({
      address: asString(item.address, '0.0.0.0'),
      port: asNumber(item.port),
      listening: asBoolean(item.listening),
    }))
  return {
    ok: asBoolean(record.ok, true),
    version: asString(record.version, ''),
    host: asString(record.host, ''),
    mcp_port: asNumber(record.mcp_port, 8787),
    admin_port: asNumber(record.admin_port, 10950),
    checks,
    firewall: {
      detected: asBoolean(firewall.detected),
      active: asBoolean(firewall.active),
      hints: asStringArray(firewall.hints),
    },
    providers: {
      total: asNumber(providers.total),
      available: asNumber(providers.available),
      stdio_total: asNumber(providers.stdio_total),
      stdio_online: asNumber(providers.stdio_online),
    },
    listeners,
  }
}

export async function getNetwork(): Promise<NetworkPayload> {
  const record: Record<string, unknown> = await apiGet<Record<string, unknown>>(`${BASE}/network`)
  const configRaw = isRecord(record.config) ? record.config : {}
  const pendingRaw = isRecord(record.pending) ? record.pending : null
  return {
    config: {
      preset: asString(configRaw.preset, 'custom'),
      bind_addresses: asStringArray(configRaw.bind_addresses),
      admin_bind_addresses: asStringArray(configRaw.admin_bind_addresses),
      ip_allowlist_enabled: asBoolean(configRaw.ip_allowlist_enabled),
      allowed_cidrs: asStringArray(configRaw.allowed_cidrs),
      allow_localhost_always: asBoolean(configRaw.allow_localhost_always, true),
    },
    effective_bind: asStringArray(record.effective_bind),
    effective_admin_bind: asStringArray(record.effective_admin_bind),
    interfaces: normalizeInterfaces(record.interfaces),
    pending:
      pendingRaw && typeof pendingRaw.deadline_epoch === 'number'
        ? {
            deadline_epoch: pendingRaw.deadline_epoch,
            rollback_preset: asString(pendingRaw.rollback_preset, 'previous'),
          }
        : null,
  }
}

export async function getStack(): Promise<StackPayload> {
  const record: Record<string, unknown> = await apiGet<Record<string, unknown>>(`${BASE}/stack`)
  const entriesRaw = Array.isArray(record.entries) ? record.entries : []
  const entries: StackEntry[] = entriesRaw.filter(isRecord) as StackEntry[]
  const hintsRaw = isRecord(record.command_hints) ? record.command_hints : {}
  const command_hints: Record<string, string | undefined> = {}
  for (const [key, value] of Object.entries(hintsRaw)) {
    if (typeof value === 'string') command_hints[key] = value
  }
  return { entries, command_hints }
}

export async function getConnectSnippets(
  tokenId: string | null,
  host: string,
): Promise<ConnectSnippets> {
  const params = new URLSearchParams()
  if (tokenId) params.set('token_id', tokenId)
  params.set('host', host)
  const raw = await apiGet<unknown>(`${BASE}/connect-snippets?${params.toString()}`)
  const record = isRecord(raw) ? raw : {}
  const clientsRaw = isRecord(record.clients) ? record.clients : {}
  const clients: Record<string, ConnectSnippet> = {}
  for (const [key, value] of Object.entries(clientsRaw)) {
    if (!isRecord(value)) continue
    const snippet = asString(value.snippet)
    if (!snippet) continue
    clients[key] = {
      label: asNullableString(value.label) ?? undefined,
      file: asNullableString(value.file) ?? undefined,
      snippet,
    }
  }
  return {
    token_id: asNullableString(record.token_id),
    base_url: asString(record.base_url, `http://${host}:8787`),
    mode: asNullableString(record.mode) ?? undefined,
    clients,
  }
}

export async function getTools(): Promise<ToolDef[]> {
  const raw = await apiGet<unknown>(`${BASE}/tools`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.tools) ? raw.tools : []
  return list.map(normalizeTool).filter((tool): tool is ToolDef => tool !== null)
}

export async function getStdioTools(id: string): Promise<ToolDef[]> {
  const raw = await apiGet<unknown>(`${BASE}/stdio/${encodeURIComponent(id)}/tools`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.tools) ? raw.tools : []
  return list.map(normalizeTool).filter((tool): tool is ToolDef => tool !== null)
}

export async function getServerLogs(id: string): Promise<string[]> {
  const raw = await apiGet<LogsPayload>(
    `${BASE}/mcp-servers/${encodeURIComponent(id)}/logs?lines=200&limit=200`,
  )
  const list = Array.isArray(raw?.logs)
    ? raw.logs
    : Array.isArray(raw?.lines)
      ? raw.lines
      : []
  return list.map((line) => (typeof line === 'string' ? line : JSON.stringify(line)))
}

export async function getWrappedKeys(): Promise<KeyRecord[]> {
  const raw = await apiGet<unknown>(`${BASE}/keys`)
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.keys) ? raw.keys : []
  const out: KeyRecord[] = []
  for (const item of list) {
    if (!isRecord(item)) continue
    out.push({
      client_id: asString(item.client_id),
      issued_at: asString(item.issued_at),
      expires_at: asString(item.expires_at),
    })
  }
  return out
}

// ---------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------

export async function probeServer(id: string): Promise<ProbeResult> {
  const raw = await apiPost<Record<string, unknown>>(
    `${BASE}/mcp-servers/${encodeURIComponent(id)}/test`,
    {},
  )
  return {
    ok: asBoolean(raw.ok),
    tool_count: asNullableNumber(raw.tool_count) ?? undefined,
    latency_ms: asNullableNumber(raw.latency_ms) ?? undefined,
    error: asNullableString(raw.error),
    stderr_tail: asStringArray(raw.stderr_tail),
  }
}

export async function restartServer(id: string): Promise<void> {
  await apiPost<unknown>(`${BASE}/mcp-servers/${encodeURIComponent(id)}/restart`, {})
}

export interface ServerPayload {
  title?: string
  category?: string
  args?: string[]
  env?: Record<string, string>
  cwd?: string
  enabled?: boolean
  rpm?: number
  url?: string
  headers?: Record<string, string>
}

export async function createStdioServer(
  id: string,
  command: string,
  payload: ServerPayload,
): Promise<void> {
  const params = new URLSearchParams()
  params.set('id', id)
  params.set('command', command)
  const { url: _url, headers: _headers, ...body } = payload
  await apiPost<unknown>(`${BASE}/mcp-servers?${params.toString()}`, body)
}

export async function createRemoteServer(id: string, payload: ServerPayload): Promise<void> {
  const params = new URLSearchParams()
  params.set('id', id)
  const { url, headers, args: _args, env: _env, cwd: _cwd, enabled: _enabled, ...rest } = payload
  const body: Record<string, unknown> = { ...rest, url: url ?? '', headers: headers ?? {} }
  await apiPost<unknown>(`${BASE}/mcp-servers?${params.toString()}`, body)
}

export async function updateServer(id: string, payload: ServerPayload): Promise<Record<string, unknown>> {
  return apiPut<Record<string, unknown>>(`${BASE}/mcp-servers/${encodeURIComponent(id)}`, payload)
}

export async function deleteServer(id: string): Promise<void> {
  await apiDelete<unknown>(`${BASE}/mcp-servers/${encodeURIComponent(id)}`)
}

export async function tryTool(tool: string, args: Record<string, unknown>): Promise<TryToolResult> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/tools/try`, {
    tool,
    arguments: args,
  })
  return {
    ok: asBoolean(raw.ok),
    duration_ms: asNumber(raw.duration_ms),
    result: raw.result,
    error: asNullableString(raw.error),
  }
}

export interface CreateTokenPayload {
  label: string
  kind: 'client' | 'admin'
  exposure_mode: string
  allowed_providers: string[] | null
  pinned_tools: string[]
  max_direct_tools: number
  rate_limit_rpm: number | null
}

export async function createToken(payload: CreateTokenPayload): Promise<IssuedToken> {
  return normalizeIssuedToken(await apiPost<unknown>(`${BASE}/tokens`, payload))
}

export interface TokenProfilePatch {
  label?: string
  exposure_mode?: string
  allowed_providers?: string[] | null
  pinned_tools?: string[]
  max_direct_tools?: number
  rate_limit_rpm?: number | null
}

export async function updateToken(id: string, patch: TokenProfilePatch): Promise<TokenInfo | null> {
  const raw = await apiPatch<unknown>(`${BASE}/tokens/${encodeURIComponent(id)}`, patch)
  if (isRecord(raw)) {
    if (isRecord(raw.token)) return normalizeToken(raw.token)
    if ('id' in raw) return normalizeToken(raw)
  }
  return null
}

export async function rotateToken(id: string, graceSeconds: number): Promise<IssuedToken> {
  const raw = await apiPost<unknown>(`${BASE}/tokens/${encodeURIComponent(id)}/rotate`, {
    grace_seconds: graceSeconds,
  })
  return normalizeIssuedToken(raw)
}

export async function revokeToken(id: string): Promise<void> {
  await apiDelete<unknown>(`${BASE}/tokens/${encodeURIComponent(id)}`)
}

export async function reloadConfig(): Promise<ConfigReloadResult> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/config/reload`, {})
  return {
    status: asString(raw.status, 'reloaded'),
    hot: asBoolean(raw.hot),
    error: asNullableString(raw.error) ?? undefined,
  }
}

export interface NetworkPutPayload {
  preset: string
  bind_addresses?: string[]
  admin_bind_addresses?: string[]
  ip_allowlist_enabled: boolean
  allowed_cidrs: string[]
  force_drop_localhost: boolean
}

export async function putNetwork(payload: NetworkPutPayload): Promise<{ confirm_within_seconds: number }> {
  const raw = await apiPut<Record<string, unknown>>(`${BASE}/network`, payload)
  return {
    confirm_within_seconds: asNumber(raw.confirm_within_seconds, 30),
  }
}

export async function confirmNetwork(): Promise<void> {
  await apiPost<unknown>(`${BASE}/network/confirm`, {})
}

export async function prewarmCache(requests: unknown[]): Promise<PrewarmOutcome[]> {
  const raw = await apiPost<unknown>(`${BASE}/cache/prewarm`, { requests })
  const list = Array.isArray(raw) ? raw : isRecord(raw) && Array.isArray(raw.results) ? raw.results : []
  const out: PrewarmOutcome[] = []
  for (const item of list) {
    if (!isRecord(item)) continue
    out.push({
      status: asString(item.status, 'error'),
      key: asNullableString(item.key) ?? undefined,
      error: asNullableString(item.error) ?? undefined,
    })
  }
  return out
}

export async function invalidateCache(request: unknown): Promise<string> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/cache/invalidate`, { request })
  return asString(raw.invalidated_key, '')
}

export async function checkUpdate(): Promise<UpdateStatus> {
  return normalizeUpdateStatus(await apiPost<unknown>(`${BASE}/update/check`, {}))
}

export async function applyUpdate(mirror?: string): Promise<UpdateApplyResult> {
  const body: Record<string, unknown> = {}
  const trimmed = mirror?.trim()
  if (trimmed) body.mirror = trimmed
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/update/apply`, body)
  return {
    ok: asBoolean(raw.ok),
    from: asNullableString(raw.from) ?? undefined,
    to: asNullableString(raw.to) ?? undefined,
    message: asNullableString(raw.message) ?? undefined,
    restarting: asBoolean(raw.restarting),
  }
}

export async function rollbackUpdate(): Promise<UpdateRollbackResult> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/update/rollback`, {})
  return {
    ok: asBoolean(raw.ok),
    message: asNullableString(raw.message) ?? undefined,
  }
}

export async function issueWrappedKey(clientId: string, ttlSeconds: number): Promise<WrappedKeyToken> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/wrapped-keys`, {
    client_id: clientId,
    ttl_seconds: ttlSeconds,
  })
  const token = asString(raw.token)
  if (!token) throw new Error('Gateway response did not include the wrapped key token')
  return { token }
}

export async function rotateWrappedKey(input: {
  client_id: string
  old_token: string
  ttl_seconds: number
}): Promise<WrappedKeyToken> {
  const raw = await apiPost<Record<string, unknown>>(`${BASE}/wrapped-keys/rotate`, input)
  const token = asString(raw.token)
  if (!token) throw new Error('Gateway response did not include the wrapped key token')
  return { token, revoked_signature: asNullableString(raw.revoked_signature) ?? undefined }
}

export async function revokeWrappedKey(input: {
  token?: string
  client_id?: string
}): Promise<void> {
  await apiPost<unknown>(`${BASE}/wrapped-keys/revoke`, input)
}
