import { defineStore } from 'pinia'
import { fetchJson, fetchText, postJson } from '../lib/api'
import {
  parsePrometheus,
  summarizeMetrics,
  type MetricsSummary,
} from '../lib/metrics'
import type {
  CacheState,
  ConfigSnapshot,
  KeyRecord,
  Overview,
  PrewarmOutcome,
  ProviderEntry,
  StdioStatus,
  ToolDefinition,
  UnifiedSearchRequest,
} from '../lib/types'

export interface HistoryPoint {
  time: string
  requests: number
  errors: number
  delta: number
}

interface AdminState {
  overview: Overview | null
  providers: ProviderEntry[]
  stdio: StdioStatus[]
  tools: ToolDefinition[]
  config: ConfigSnapshot | null
  cache: CacheState | null
  keysList: KeyRecord[]
  metricsRaw: string
  metricsSummary: MetricsSummary | null
  history: HistoryPoint[]
  loading: boolean
  error: string
  lastUpdated: string | null
  autoRefresh: boolean
}

const HISTORY_LIMIT = 90

export const useAdminStore = defineStore('admin', {
  state: (): AdminState => ({
    overview: null,
    providers: [],
    stdio: [],
    tools: [],
    config: null,
    cache: null,
    keysList: [],
    metricsRaw: '',
    metricsSummary: null,
    history: [],
    loading: false,
    error: '',
    lastUpdated: null,
    autoRefresh: true,
  }),

  actions: {
    async refreshAll(): Promise<void> {
      this.loading = true
      try {
        const tasks: Promise<unknown>[] = [
          this.loadOverview(),
          this.loadProviders(),
          this.loadStdio(),
          this.loadTools(),
          this.loadConfig(),
          this.loadCache(),
          this.loadKeys(),
          this.loadMetrics(),
        ]
        await Promise.allSettled(tasks)
        this.lastUpdated = new Date().toLocaleTimeString('zh-CN', { hour12: false })
        this.error = ''
      } finally {
        this.loading = false
      }
    },

    async loadKeys(): Promise<void> {
      try {
        const payload = await fetchJson<{ keys: KeyRecord[] }>('/api/v1/admin/keys')
        this.keysList = payload.keys
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadOverview(): Promise<void> {
      try {
        this.overview = await fetchJson<Overview>('/api/v1/admin/overview')
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadProviders(): Promise<void> {
      try {
        this.providers = await fetchJson<ProviderEntry[]>('/api/v1/providers')
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadStdio(): Promise<void> {
      try {
        this.stdio = await fetchJson<StdioStatus[]>('/api/v1/admin/stdio')
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadTools(): Promise<void> {
      try {
        const payload = await fetchJson<{ tools: ToolDefinition[] }>('/api/v1/admin/tools')
        this.tools = payload.tools
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadConfig(): Promise<void> {
      try {
        this.config = await fetchJson<ConfigSnapshot>('/api/v1/admin/config')
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadCache(): Promise<void> {
      try {
        this.cache = await fetchJson<CacheState>('/api/v1/admin/cache')
      } catch (error) {
        this.recordError(error)
      }
    },

    async loadMetrics(): Promise<void> {
      try {
        const raw = await fetchText('/api/v1/admin/metrics')
        this.metricsRaw = raw
        const families = parsePrometheus(raw)
        this.metricsSummary = summarizeMetrics(families)
        this.pushHistoryPoint()
      } catch (error) {
        this.recordError(error)
      }
    },

    pushHistoryPoint(): void {
      const summary = this.metricsSummary
      if (!summary) return
      const previous = this.history[this.history.length - 1]
      const delta = previous ? Math.max(0, summary.requests - previous.requests) : 0
      this.history.push({
        time: new Date().toLocaleTimeString('zh-CN', { hour12: false, minute: '2-digit', second: '2-digit' }),
        requests: summary.requests,
        errors: summary.errors,
        delta,
      })
      if (this.history.length > HISTORY_LIMIT) {
        this.history.shift()
      }
    },

    reloadConfig(): Promise<{ status: string }> {
      return postJson<{ status: string }>('/api/v1/admin/config/reload', {})
    },

    issueKey(clientId: string, ttlSeconds: number): Promise<{ token: string }> {
      return postJson<{ token: string }>('/api/v1/admin/wrapped-keys', {
        client_id: clientId,
        ttl_seconds: ttlSeconds,
      })
    },

    revokeKey(input: { token?: string; client_id?: string }): Promise<unknown> {
      return postJson('/api/v1/admin/wrapped-keys/revoke', input)
    },

    rotateKey(input: {
      client_id: string
      old_token: string
      ttl_seconds: number
    }): Promise<{ token: string; revoked_signature: string }> {
      return postJson<{ token: string; revoked_signature: string }>(
        '/api/v1/admin/wrapped-keys/rotate',
        input,
      )
    },

    async listStdioTools(providerId: string): Promise<ToolDefinition[]> {
      return fetchJson<ToolDefinition[]>(`/api/v1/admin/stdio/${encodeURIComponent(providerId)}/tools`)
    },

    prewarm(requests: UnifiedSearchRequest[]): Promise<{ results: PrewarmOutcome[] }> {
      return postJson<{ results: PrewarmOutcome[] }>('/api/v1/admin/cache/prewarm', { requests })
    },

    invalidate(request: UnifiedSearchRequest): Promise<{ invalidated_key: string }> {
      return postJson<{ invalidated_key: string }>('/api/v1/admin/cache/invalidate', { request })
    },

    search(request: UnifiedSearchRequest): Promise<unknown> {
      return postJson('/api/v1/search', request)
    },

    recordError(error: unknown): void {
      const message = error instanceof Error ? error.message : String(error)
      // 401 交给全局鉴权提示；其余错误保留最新一条供视图展示
      if (!message.includes('HTTP 401')) {
        this.error = message
      }
    },
  },
})
