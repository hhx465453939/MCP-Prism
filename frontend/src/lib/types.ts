// 与后端 REST 契约对应（SPEC §4.1）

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

export interface ProviderEntry {
  id: string
  title: string
  category: string
  available: boolean
  base_url: string | null
  capabilities: string[]
  requires_api_key: boolean
  notes: string | null
}

export interface StdioStatus {
  id: string
  title: string
  category: string
  command: string
  enabled: boolean
  online: boolean
  tool_count: number
}

export interface ToolDefinition {
  name: string
  description: string
  inputSchema: unknown
  origin: 'builtin' | 'stdio'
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

export interface ConfigSnapshot {
  host: string
  port: number
  admin_port: number
  require_client_key: boolean
  routing_mode: string
  proxy_mode: string
  redis_enabled: boolean
  metrics_enabled: boolean
  providers: ProviderEntry[]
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
  status: 'ok' | 'error'
  key?: string
  error?: string
}
