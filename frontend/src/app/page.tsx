'use client'

import type { ReactNode } from 'react'
import {
  Activity,
  ArrowRight,
  Blocks,
  CloudDownload,
  Gauge,
  RefreshCw,
  Server,
  Timer,
} from 'lucide-react'
import { getCalls, getMetricsSummary } from '@/lib/admin'
import type { MetricsSummary } from '@/lib/metrics'
import type { CallRow } from '@/lib/types'
import { usePolled } from '@/lib/hooks'
import {
  formatMs,
  formatNumber,
  formatPercent,
  formatVersion,
} from '@/lib/format'
import { cn } from '@/lib/utils'
import { AppLink } from '@/components/app-link'
import { QuickConnect } from '@/components/quick-connect'
import { usePrism } from '@/components/prism-provider'
import { Badge } from '@/components/ui/badge'
import { Button, buttonClasses } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { PageHeader } from '@/components/ui/page-header'
import { StatusDot, type StatusTone } from '@/components/ui/status-dot'

function median(values: number[]): number | null {
  if (values.length === 0) return null
  const sorted = [...values].sort((a, b) => a - b)
  const middle = Math.floor(sorted.length / 2)
  if (sorted.length % 2 === 1) return sorted[middle] ?? null
  const low = sorted[middle - 1]
  const high = sorted[middle]
  if (low === undefined || high === undefined) return null
  return (low + high) / 2
}

interface KpiCardProps {
  label: string
  value: string
  hint: ReactNode
  icon: ReactNode
  accent?: 'healthy' | 'degraded' | 'error' | 'neutral'
  testId: string
  loading?: boolean
}

function KpiCard({ label, value, hint, icon, accent = 'neutral', testId, loading = false }: KpiCardProps) {
  const dotTone: StatusTone =
    accent === 'healthy' ? 'healthy' : accent === 'degraded' ? 'degraded' : accent === 'error' ? 'error' : 'neutral'
  return (
    <Card data-testid={testId} className="group relative overflow-hidden p-4 transition-colors hover:border-border-strong">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-[0.08em] text-fg-muted">
          <StatusDot tone={dotTone} />
          {label}
        </span>
        <span className="flex h-6 w-6 items-center justify-center rounded-md border border-border bg-elevated text-fg-muted">
          {icon}
        </span>
      </div>
      {loading ? (
        <Skeleton className="mt-3 h-8 w-24" />
      ) : (
        <p className="tabular mt-2.5 text-[26px] font-semibold leading-none tracking-tight text-fg">
          {value}
        </p>
      )}
      <div className="mt-2.5 text-[11px] leading-relaxed text-fg-muted">{hint}</div>
    </Card>
  )
}

function RuntimeRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-3 border-b border-border/70 py-2 last:border-b-0">
      <span className="text-[11px] text-fg-muted">{label}</span>
      <span className="flex min-w-0 items-center justify-end gap-1.5 font-mono text-[11px] text-fg">
        {children}
      </span>
    </div>
  )
}

export default function OverviewPage() {
  const { overview, overviewError, servers, serversError, tokens, updateStatus, refreshAll } = usePrism()
  const callsPoll = usePolled<CallRow[]>(() => getCalls(200), 15_000)
  const metricsPoll = usePolled<MetricsSummary>(() => getMetricsSummary(), 15_000)

  const calls = callsPoll.data ?? []
  const metrics = metricsPoll.data
  const loadingCalls = callsPoll.loading && callsPoll.data === null
  const loadingMetrics = metricsPoll.loading && metricsPoll.data === null
  const loadingServers = servers.length === 0 && serversError === null && overview === null

  const totalServers = servers.length
  const onlineServers = servers.filter((server) => server.online).length
  const serversValue =
    totalServers > 0
      ? `${onlineServers}/${totalServers}`
      : overview
        ? `${overview.providers_available}/${overview.providers_total}`
        : '—'
  const toolsCount = servers.reduce((sum, server) => sum + server.tool_count, 0)

  const now = Date.now()
  const calls24h = calls.filter((call) => {
    const timestamp = Date.parse(call.at)
    return Number.isNaN(timestamp) ? true : now - timestamp <= 24 * 60 * 60 * 1000
  })
  const p50Ms = median(calls24h.map((call) => call.duration_ms))
  const cacheHitRate = metrics?.cacheHitRate ?? null

  const refresh = () => {
    refreshAll()
    callsPoll.refresh()
    metricsPoll.refresh()
  }
  const anyLoading = callsPoll.loading || metricsPoll.loading

  const update = updateStatus

  return (
    <div data-testid="page-overview" className="flex flex-col gap-5">
      <PageHeader
        eyebrow="Workspace"
        title="Overview"
        description="Gateway health, one-paste agent onboarding and the live server fleet at a glance."
        actions={
          <>
            <Button variant="secondary" size="sm" onClick={refresh} data-testid="overview-refresh">
              <RefreshCw className={cn('h-3.5 w-3.5', anyLoading && 'animate-spin')} aria-hidden="true" />
              Refresh
            </Button>
            <AppLink href="/keys" className={buttonClasses('primary', 'sm')}>
              Manage access
              <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </AppLink>
          </>
        }
      />

      {update?.update_available ? (
        <div
          data-testid="update-banner"
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-degraded/30 bg-status-degraded/[0.07] px-4 py-3"
        >
          <div className="flex min-w-0 items-start gap-2.5">
            <CloudDownload className="mt-0.5 h-4 w-4 shrink-0 text-status-degraded" aria-hidden="true" />
            <div className="min-w-0">
              <p className="text-[13px] font-medium text-fg">
                Update available · {formatVersion(update.latest_version)}
                <span className="ml-2 font-mono text-[11px] font-normal text-fg-muted">
                  current {formatVersion(update.current_version)}
                </span>
              </p>
              <p className="mt-0.5 line-clamp-2 text-xs leading-relaxed text-fg-muted">
                {update.release_notes?.trim()
                  ? update.release_notes.trim().split('\n')[0]
                  : 'A newer GitHub Release is available for this gateway.'}
              </p>
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {update.release_url ? (
              <a
                href={update.release_url}
                target="_blank"
                rel="noreferrer"
                className="text-xs text-fg-muted underline-offset-2 hover:text-fg hover:underline"
              >
                Release notes
              </a>
            ) : null}
            <AppLink href="/settings" className={buttonClasses('secondary', 'sm')}>
              Review update
              <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </AppLink>
          </div>
        </div>
      ) : null}

      {overviewError && !overview ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-status-error/30 bg-status-error/10 px-4 py-3 text-xs text-status-error"
        >
          <span>Could not load gateway overview: {overviewError}</span>
          <Button variant="secondary" size="sm" onClick={refresh}>
            Retry
          </Button>
        </div>
      ) : null}

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <KpiCard
          testId="kpi-online-servers"
          label="Online Servers"
          value={serversValue}
          icon={<Server className="h-3.5 w-3.5" aria-hidden="true" />}
          accent={
            totalServers === 0
              ? 'neutral'
              : onlineServers === totalServers
                ? 'healthy'
                : onlineServers > 0
                  ? 'degraded'
                  : 'error'
          }
          loading={loadingServers}
          hint={
            overview ? (
              <span>
                stdio {overview.stdio_online}/{overview.stdio_total} · providers{' '}
                {overview.providers_available}/{overview.providers_total}
              </span>
            ) : (
              <span>Waiting for gateway snapshot…</span>
            )
          }
        />
        <KpiCard
          testId="kpi-indexed-tools"
          label="Indexed Tools"
          value={loadingServers ? '—' : formatNumber(toolsCount)}
          icon={<Blocks className="h-3.5 w-3.5" aria-hidden="true" />}
          accent={toolsCount > 0 ? 'healthy' : 'neutral'}
          loading={loadingServers}
          hint={
            totalServers > 0
              ? `${totalServers} server${totalServers === 1 ? '' : 's'} in the unified catalog`
              : 'No server catalog loaded yet'
          }
        />
        <KpiCard
          testId="kpi-calls"
          label="24h Calls · P50"
          value={loadingCalls ? '—' : formatNumber(calls24h.length)}
          icon={<Timer className="h-3.5 w-3.5" aria-hidden="true" />}
          accent={calls24h.some((call) => !call.ok) ? 'degraded' : 'neutral'}
          loading={loadingCalls}
          hint={
            <span>
              P50 {formatMs(p50Ms)} · {formatNumber(calls.length)} recent call
              {calls.length === 1 ? '' : 's'} buffered
            </span>
          }
        />
        <KpiCard
          testId="kpi-cache-hit"
          label="Cache Hit Rate"
          value={loadingMetrics ? '—' : formatPercent(cacheHitRate)}
          icon={<Gauge className="h-3.5 w-3.5" aria-hidden="true" />}
          accent={cacheHitRate != null && cacheHitRate > 0 ? 'healthy' : 'neutral'}
          loading={loadingMetrics}
          hint={
            metrics && metrics.requests > 0 ? (
              <span>
                {formatNumber(metrics.cacheHits)} hits / {formatNumber(metrics.requests)} requests · errors{' '}
                {formatNumber(metrics.errors)}
              </span>
            ) : (
              <span>No unified-search requests recorded this process</span>
            )
          }
        />
      </div>

      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_300px]">
        <Card className="relative overflow-hidden">
          <div className="pointer-events-none absolute inset-0 prism-hero-glow" aria-hidden="true" />
          <div className="relative p-5">
            <QuickConnect />
          </div>
        </Card>

        <Card className="flex flex-col">
          <div className="flex items-center justify-between border-b border-border px-4 py-3">
            <span className="flex items-center gap-2 text-[13px] font-semibold tracking-tight text-fg">
              <Activity className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
              Gateway runtime
            </span>
            <StatusDot tone={onlineServers > 0 || !overview ? 'healthy' : 'degraded'} pulse />
          </div>
          <div className="flex-1 px-4 py-2">
            {overview ? (
              <>
                <RuntimeRow label="Version">
                  <Badge tone="neutral" className="font-mono">
                    {formatVersion(overview.version)}
                  </Badge>
                </RuntimeRow>
                <RuntimeRow label="Gateway">
                  <span className="truncate">
                    {overview.host}:{overview.port}
                  </span>
                </RuntimeRow>
                <RuntimeRow label="Console port">
                  <span>{overview.admin_port}</span>
                </RuntimeRow>
                <RuntimeRow label="Routing mode">
                  <span className="truncate">{overview.routing_mode}</span>
                </RuntimeRow>
                <RuntimeRow label="Proxy mode">
                  <span className="truncate">{overview.proxy_mode}</span>
                </RuntimeRow>
                <RuntimeRow label="Cache">
                  <span className="flex items-center gap-1.5">
                    <StatusDot tone={overview.memory_cache_enabled ? 'healthy' : 'neutral'} />
                    memory
                    <span className="text-fg-muted/40">·</span>
                    <StatusDot tone={overview.redis_enabled ? 'healthy' : 'neutral'} />
                    redis
                  </span>
                </RuntimeRow>
                <RuntimeRow label="SSE sessions">
                  <span className="tabular">{overview.sse_sessions}</span>
                </RuntimeRow>
                <RuntimeRow label="Client key gate">
                  <Badge tone={overview.require_client_key ? 'degraded' : 'neutral'}>
                    {overview.require_client_key ? 'enforced' : 'off'}
                  </Badge>
                </RuntimeRow>
              </>
            ) : (
              <div className="space-y-2 py-2">
                {Array.from({ length: 6 }).map((_, index) => (
                  <Skeleton key={index} className="h-5 w-full" />
                ))}
              </div>
            )}
          </div>
          <div className="border-t border-border px-4 py-3">
            <AppLink
              href="/activity"
              className="flex items-center justify-between text-xs text-fg-muted transition-colors hover:text-fg"
            >
              <span>Inspect calls &amp; cache</span>
              <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </AppLink>
          </div>
        </Card>
      </div>

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-5 py-3">
          <div>
            <h2 className="text-[13px] font-semibold tracking-tight text-fg">Server health</h2>
            <p className="mt-0.5 text-xs text-fg-muted">
              Click a server to jump into its tools in Servers &amp; Tools.
            </p>
          </div>
          <AppLink href="/servers" className={buttonClasses('secondary', 'sm')}>
            Open Servers &amp; Tools
            <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
          </AppLink>
        </div>
        <div className="p-4">
          {serversError && servers.length === 0 ? (
            <EmptyState
              icon={<Server className="h-4 w-4" aria-hidden="true" />}
              title="Server catalog unavailable"
              description={serversError}
              action={
                <Button variant="secondary" size="sm" onClick={refresh}>
                  Retry
                </Button>
              }
            />
          ) : servers.length === 0 ? (
            loadingServers ? (
              <div className="flex flex-wrap gap-2">
                {Array.from({ length: 8 }).map((_, index) => (
                  <Skeleton key={index} className="h-8 w-32 rounded-lg" />
                ))}
              </div>
            ) : (
              <EmptyState
                icon={<Server className="h-4 w-4" aria-hidden="true" />}
                title="No servers registered yet"
                description="Add a stdio or remote MCP server from the Servers & Tools workspace."
                action={
                  <AppLink href="/servers" className={buttonClasses('secondary', 'sm')}>
                    Add a server
                  </AppLink>
                }
              />
            )
          ) : (
            <div className="flex flex-wrap gap-1.5" data-testid="health-strip">
              {servers.map((server) => {
                const tone: StatusTone = server.online ? 'healthy' : server.error_summary ? 'error' : 'neutral'
                return (
                  <a
                    key={server.id}
                    href={`/servers?server=${encodeURIComponent(server.id)}`}
                    data-testid="health-pill"
                    title={server.error_summary ?? `${server.kind} · ${server.tool_count} tools`}
                    className="group inline-flex items-center gap-2 rounded-lg border border-border bg-bg/40 px-2.5 py-1.5 text-xs text-fg-muted transition-colors hover:border-border-strong hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
                  >
                    <StatusDot tone={tone} />
                    <span className="max-w-[180px] truncate font-medium text-fg">
                      {server.title || server.id}
                    </span>
                    <span className="tabular font-mono text-[10px] text-fg-muted/75">
                      {server.tool_count}
                    </span>
                  </a>
                )
              })}
            </div>
          )}
        </div>
      </Card>

      <p className="flex items-center justify-between gap-3 px-1 font-mono text-[10px] text-fg-muted/50">
        <span>MCP Prism Studio · static export · local admin plane</span>
        <span>{tokens.filter((token) => !token.revoked).length} active credentials</span>
      </p>
    </div>
  )
}
