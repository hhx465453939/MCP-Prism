'use client'

import { useMemo, useState } from 'react'
import {
  Activity,
  CircleAlert,
  Database,
  Gauge,
  RefreshCw,
  Search,
  Timer,
  Trash2,
  Zap,
} from 'lucide-react'
import { toast } from 'sonner'
import {
  getCacheState,
  getCalls,
  getMetricsSummary,
  invalidateCache,
  prewarmCache,
} from '@/lib/admin'
import { formatClock, formatMs, formatNumber, formatPercent } from '@/lib/format'
import { usePolled } from '@/lib/hooks'
import type { MetricsSummary } from '@/lib/metrics'
import type { CacheState, CallRow, PrewarmOutcome } from '@/lib/types'
import { cn, errorMessage, isRecord } from '@/lib/utils'
import { LatencySparkline } from '@/components/latency-sparkline'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle, CardTitleIcon } from '@/components/ui/card'
import { CodeBlock } from '@/components/ui/code-block'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { Select, Textarea } from '@/components/ui/input'
import { PageHeader } from '@/components/ui/page-header'
import { StatusDot, type StatusTone } from '@/components/ui/status-dot'
import { Switch } from '@/components/ui/switch'

type OutcomeFilter = 'all' | 'ok' | 'error'

const PREWARM_PLACEHOLDER = `[
  {
    "query": "example query",
    "search_type": "web",
    "options": { "limit": 5 }
  }
]`

const INVALIDATE_PLACEHOLDER = `{
  "query": "example query",
  "search_type": "web",
  "options": { "limit": 5 }
}`

function percentile(sorted: number[], q: number): number | null {
  if (sorted.length === 0) return null
  const index = Math.min(sorted.length - 1, Math.max(0, Math.ceil(q * sorted.length) - 1))
  return sorted[index] ?? null
}

interface StatCardProps {
  label: string
  value: string
  hint: string
  tone?: StatusTone
  icon: React.ReactNode
  testId?: string
}

function StatCard({ label, value, hint, tone = 'neutral', icon, testId }: StatCardProps) {
  return (
    <Card data-testid={testId} className="p-4">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-[0.08em] text-fg-muted">
          <StatusDot tone={tone} />
          {label}
        </span>
        <span className="flex h-6 w-6 items-center justify-center rounded-md border border-border bg-elevated text-fg-muted">
          {icon}
        </span>
      </div>
      <p className="tabular mt-2.5 text-[24px] font-semibold leading-none tracking-tight text-fg">
        {value}
      </p>
      <p className="mt-2 text-[11px] leading-relaxed text-fg-muted">{hint}</p>
    </Card>
  )
}

export default function ActivityPage() {
  const [autoRefresh, setAutoRefresh] = useState(true)
  const [search, setSearch] = useState('')
  const [outcomeFilter, setOutcomeFilter] = useState<OutcomeFilter>('all')
  const [callerFilter, setCallerFilter] = useState('all')

  const callsPoll = usePolled<CallRow[]>(() => getCalls(200), autoRefresh ? 5000 : 0)
  const metricsPoll = usePolled<MetricsSummary>(() => getMetricsSummary(), autoRefresh ? 5000 : 0)
  const cachePoll = usePolled<CacheState>(() => getCacheState(), autoRefresh ? 10000 : 0)

  const calls = useMemo(() => callsPoll.data ?? [], [callsPoll.data])
  const metrics = metricsPoll.data
  const cache = cachePoll.data
  const callsLoading = callsPoll.loading && callsPoll.data === null

  const [prewarmText, setPrewarmText] = useState('')
  const [invalidateText, setInvalidateText] = useState('')
  const [prewarmBusy, setPrewarmBusy] = useState(false)
  const [invalidateBusy, setInvalidateBusy] = useState(false)
  const [prewarmResults, setPrewarmResults] = useState<PrewarmOutcome[] | null>(null)
  const [invalidatedKey, setInvalidatedKey] = useState<string | null>(null)

  const refreshAll = () => {
    callsPoll.refresh()
    metricsPoll.refresh()
    cachePoll.refresh()
  }

  const stats = useMemo(() => {
    const durations = calls.map((call) => call.duration_ms).filter((value) => Number.isFinite(value))
    const sorted = [...durations].sort((a, b) => a - b)
    const failed = calls.filter((call) => !call.ok).length
    return {
      total: calls.length,
      failed,
      errorRate: calls.length > 0 ? failed / calls.length : 0,
      p50: percentile(sorted, 0.5),
      p95: percentile(sorted, 0.95),
      p99: percentile(sorted, 0.99),
    }
  }, [calls])

  const callers = useMemo(() => {
    const labels = new Set<string>()
    for (const call of calls) {
      if (call.token_label) labels.add(call.token_label)
    }
    return [...labels].sort((a, b) => a.localeCompare(b))
  }, [calls])

  const filteredCalls = useMemo(() => {
    const needle = search.trim().toLowerCase()
    return calls.filter((call) => {
      if (outcomeFilter === 'ok' && !call.ok) return false
      if (outcomeFilter === 'error' && call.ok) return false
      if (callerFilter !== 'all' && call.token_label !== callerFilter) return false
      if (!needle) return true
      return [call.token_label, call.method, call.target, call.error ?? '']
        .join(' ')
        .toLowerCase()
        .includes(needle)
    })
  }, [callerFilter, calls, outcomeFilter, search])

  const latencySeries = useMemo(() => {
    // Calls arrive newest-first; the sparkline reads oldest → newest.
    return calls
      .slice(0, 80)
      .map((call) => call.duration_ms)
      .reverse()
  }, [calls])

  const calling = useMemo(() => {
    if (!callsPoll.lastUpdated) return '—'
    return formatClock(callsPoll.lastUpdated.toISOString())
  }, [callsPoll.lastUpdated])

  const hasCallFilters = search.trim().length > 0 || outcomeFilter !== 'all' || callerFilter !== 'all'

  const handlePrewarm = async () => {
    if (prewarmBusy) return
    let parsed: unknown
    try {
      parsed = prewarmText.trim() ? (JSON.parse(prewarmText) as unknown) : null
    } catch (err) {
      toast.error('Prewarm body is not valid JSON', { description: errorMessage(err) })
      return
    }
    const requests = Array.isArray(parsed) ? parsed : parsed ? [parsed] : []
    if (requests.length === 0) {
      toast.error('Add at least one UnifiedSearchRequest object (or an array of them).')
      return
    }
    const invalidIndex = requests.findIndex(
      (item) => !isRecord(item) || typeof item.query !== 'string' || item.query.trim() === '',
    )
    if (invalidIndex >= 0) {
      toast.error(`Request #${invalidIndex + 1} needs a non-empty "query" string.`)
      return
    }
    setPrewarmBusy(true)
    setPrewarmResults(null)
    try {
      const results = await prewarmCache(requests)
      setPrewarmResults(results)
      const okCount = results.filter((item) => item.status === 'ok').length
      if (okCount === results.length) {
        toast.success(`Prewarmed ${okCount}/${results.length} request${results.length === 1 ? '' : 's'}`)
      } else {
        toast.warning(`Prewarmed ${okCount}/${results.length} requests`, {
          description: 'Some requests failed — inspect the per-request results below.',
        })
      }
      metricsPoll.refresh()
      cachePoll.refresh()
    } catch (err) {
      toast.error('Prewarm failed', { description: errorMessage(err) })
    } finally {
      setPrewarmBusy(false)
    }
  }

  const handleInvalidate = async () => {
    if (invalidateBusy) return
    let parsed: unknown
    try {
      parsed = JSON.parse(invalidateText)
    } catch (err) {
      toast.error('Invalidate body is not valid JSON', { description: errorMessage(err) })
      return
    }
    if (!isRecord(parsed) || typeof parsed.query !== 'string' || parsed.query.trim() === '') {
      toast.error('Invalidate body must be a UnifiedSearchRequest object with a non-empty "query".')
      return
    }
    setInvalidateBusy(true)
    setInvalidatedKey(null)
    try {
      const key = await invalidateCache(parsed)
      setInvalidatedKey(key)
      toast.success('Cache entry invalidated')
      metricsPoll.refresh()
      cachePoll.refresh()
    } catch (err) {
      toast.error('Invalidate failed', { description: errorMessage(err) })
    } finally {
      setInvalidateBusy(false)
    }
  }

  const metricP50 = metrics?.latency.p50 != null ? metrics.latency.p50 * 1000 : null
  const metricP95 = metrics?.latency.p95 != null ? metrics.latency.p95 * 1000 : null

  return (
    <div data-testid="page-activity" className="flex flex-col gap-5">
      <PageHeader
        eyebrow="Operations"
        title="Activity &amp; Cache"
        description="Live call log with caller attribution and latency, plus Unified Search cache health and manual prewarm/invalidate controls."
        actions={
          <>
            <label
              htmlFor="activity-auto-refresh"
              className="flex cursor-pointer items-center gap-2 text-xs text-fg-muted"
            >
              <Switch
                id="activity-auto-refresh"
                checked={autoRefresh}
                onCheckedChange={setAutoRefresh}
                data-testid="auto-refresh"
              />
              Auto refresh
            </label>
            <Button variant="secondary" size="sm" onClick={refreshAll} data-testid="activity-refresh">
              <RefreshCw
                className={cn('h-3.5 w-3.5', (callsPoll.loading || metricsPoll.loading) && 'animate-spin')}
                aria-hidden="true"
              />
              Refresh
            </Button>
          </>
        }
      />

      {callsPoll.error || metricsPoll.error ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-status-error/30 bg-status-error/10 px-4 py-3 text-xs text-status-error"
        >
          <span className="flex items-center gap-2">
            <CircleAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            Live refresh hit an error: {callsPoll.error ?? metricsPoll.error}
          </span>
          <Button variant="secondary" size="sm" onClick={refreshAll}>
            Retry
          </Button>
        </div>
      ) : null}

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <StatCard
          testId="activity-stat-total"
          label="Calls buffered"
          value={callsLoading ? '—' : formatNumber(stats.total)}
          hint="In-memory ring buffer, newest first, capped at 200."
          icon={<Activity className="h-3.5 w-3.5" aria-hidden="true" />}
          tone="healthy"
        />
        <StatCard
          testId="activity-stat-errors"
          label="Failures"
          value={callsLoading ? '—' : formatNumber(stats.failed)}
          hint={`Error rate ${formatPercent(stats.errorRate)}`}
          icon={<CircleAlert className="h-3.5 w-3.5" aria-hidden="true" />}
          tone={stats.failed > 0 ? 'error' : 'neutral'}
        />
        <StatCard
          testId="activity-stat-p50"
          label="P50 latency"
          value={callsLoading ? '—' : formatMs(stats.p50)}
          hint={`P95 ${formatMs(stats.p95)} · P99 ${formatMs(stats.p99)} from buffered calls`}
          icon={<Timer className="h-3.5 w-3.5" aria-hidden="true" />}
          tone="neutral"
        />
        <StatCard
          testId="activity-stat-hit"
          label="Cache hit rate"
          value={metrics ? formatPercent(metrics.cacheHitRate) : '—'}
          hint={
            metrics
              ? `${formatNumber(metrics.cacheHits)} hits / ${formatNumber(metrics.requests)} search requests`
              : 'Waiting for metrics exposition…'
          }
          icon={<Gauge className="h-3.5 w-3.5" aria-hidden="true" />}
          tone={(metrics?.cacheHitRate ?? 0) > 0 ? 'healthy' : 'neutral'}
        />
      </div>

      <Card>
        <CardHeader>
          <div>
            <CardTitle className="flex items-center gap-2">
              <CardTitleIcon className="h-6 w-6">
                <Timer className="h-3.5 w-3.5" aria-hidden="true" />
              </CardTitleIcon>
              Latency sparkline
            </CardTitle>
            <CardDescription>
              End-to-end call duration for the most recent requests (pure SVG, no chart runtime).
            </CardDescription>
          </div>
          {metrics ? (
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge tone="neutral" className="font-mono">
                metrics p50 {formatMs(metricP50)}
              </Badge>
              <Badge tone="neutral" className="font-mono">
                p95 {formatMs(metricP95)}
              </Badge>
            </div>
          ) : null}
        </CardHeader>
        <CardContent>
          {callsLoading ? (
            <Skeleton className="h-[140px] w-full rounded-lg" />
          ) : (
            <LatencySparkline points={latencySeries} />
          )}
        </CardContent>
      </Card>

      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_360px]">
        <Card className="overflow-hidden">
          <CardHeader className="border-b border-border pb-3">
            <div>
              <CardTitle>Call log</CardTitle>
              <CardDescription>
                /mcp tool calls and unified-search requests, annotated with caller label and token.
              </CardDescription>
            </div>
            <span className="shrink-0 whitespace-nowrap font-mono text-[10px] text-fg-muted/70">
              updated {calling}
            </span>
          </CardHeader>
          <div className="flex flex-wrap items-center gap-2 border-b border-border px-5 py-3">
            <div className="relative min-w-[180px] flex-1">
              <Search
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-muted/70"
                aria-hidden="true"
              />
              <input
                value={search}
                onChange={(event) => setSearch(event.target.value)}
                placeholder="Search caller, method, target, error…"
                aria-label="Search calls"
                data-testid="call-search"
                className="h-8 w-full rounded-lg border border-border bg-bg/60 pl-8 pr-3 text-xs text-fg placeholder:text-fg-muted/60 focus:border-accent/50 focus:outline-none focus:ring-2 focus:ring-accent/15"
              />
            </div>
            <Select
              value={outcomeFilter}
              onChange={(event) => setOutcomeFilter(event.target.value as OutcomeFilter)}
              wrapperClassName="w-[130px]"
              className="h-8 text-xs"
              aria-label="Filter by outcome"
              data-testid="call-outcome-filter"
            >
              <option value="all">All outcomes</option>
              <option value="ok">OK only</option>
              <option value="error">Errors only</option>
            </Select>
            <Select
              value={callerFilter}
              onChange={(event) => setCallerFilter(event.target.value)}
              wrapperClassName="w-[150px]"
              className="h-8 text-xs"
              aria-label="Filter by caller"
              data-testid="call-caller-filter"
            >
              <option value="all">All callers</option>
              {callers.map((label) => (
                <option key={label} value={label}>
                  {label}
                </option>
              ))}
            </Select>
            {hasCallFilters ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setSearch('')
                  setOutcomeFilter('all')
                  setCallerFilter('all')
                }}
                data-testid="call-clear-filters"
              >
                Clear
              </Button>
            ) : null}
          </div>

          {callsLoading ? (
            <div className="space-y-2 p-5">
              {Array.from({ length: 8 }).map((_, index) => (
                <Skeleton key={index} className="h-8 w-full" />
              ))}
            </div>
          ) : calls.length === 0 ? (
            <div className="p-5">
              <EmptyState
                icon={<Activity className="h-4 w-4" aria-hidden="true" />}
                title="No calls captured yet"
                description="Calls to /mcp and Unified Search show up here as soon as a client starts using the gateway. Send a request or run a tool from Servers & Tools to populate the log."
              />
            </div>
          ) : filteredCalls.length === 0 ? (
            <div className="p-5">
              <EmptyState
                icon={<Search className="h-4 w-4" aria-hidden="true" />}
                title="No calls match these filters"
                description="Try a broader search, another caller, or reset the outcome filter."
                action={
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      setSearch('')
                      setOutcomeFilter('all')
                      setCallerFilter('all')
                    }}
                  >
                    Clear filters
                  </Button>
                }
              />
            </div>
          ) : (
            <div className="max-h-[520px] overflow-auto">
              <table className="w-full min-w-[820px] border-collapse text-left">
                <thead className="sticky top-0 z-10 bg-surface">
                  <tr className="border-b border-border">
                    <th className="px-5 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Time
                    </th>
                    <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Caller
                    </th>
                    <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Method
                    </th>
                    <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Target
                    </th>
                    <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Status
                    </th>
                    <th className="px-3 py-2 text-right font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Latency
                    </th>
                    <th className="px-5 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                      Error
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {filteredCalls.map((call, index) => (
                    <tr
                      key={`${call.at}-${call.method}-${call.target}-${index}`}
                      data-testid="call-row"
                      className="border-b border-border/60 transition-colors last:border-b-0 hover:bg-elevated/35"
                    >
                      <td
                        className="tabular whitespace-nowrap px-5 py-2.5 font-mono text-[11px] text-fg-muted"
                        title={call.at}
                      >
                        {formatClock(call.at)}
                      </td>
                      <td className="px-3 py-2.5">
                        <span
                          className={cn(
                            'whitespace-nowrap font-mono text-[11px]',
                            call.token_label === 'anonymous' ? 'text-fg-muted/70' : 'text-fg',
                          )}
                        >
                          {call.token_label || 'anonymous'}
                        </span>
                      </td>
                      <td className="whitespace-nowrap px-3 py-2.5 font-mono text-[11px] text-fg-muted">
                        {call.method}
                      </td>
                      <td className="max-w-[220px] px-3 py-2.5">
                        <span className="block truncate font-mono text-[11px] text-fg" title={call.target}>
                          {call.target || '—'}
                        </span>
                      </td>
                      <td className="whitespace-nowrap px-3 py-2.5">
                        <span className="inline-flex items-center gap-1.5 text-[11px]">
                          <StatusDot tone={call.ok ? 'healthy' : 'error'} />
                          <span className={call.ok ? 'text-fg-muted' : 'text-status-error'}>
                            {call.ok ? 'ok' : 'error'}
                          </span>
                        </span>
                      </td>
                      <td className="tabular whitespace-nowrap px-3 py-2.5 text-right font-mono text-[11px] text-fg-muted">
                        {formatMs(call.duration_ms)}
                      </td>
                      <td className="max-w-[180px] px-5 py-2.5">
                        <span
                          className={cn(
                            'block truncate text-[11px]',
                            call.error ? 'text-status-error' : 'text-fg-muted/40',
                          )}
                          title={call.error ?? undefined}
                        >
                          {call.error || '—'}
                        </span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-bg/20 px-5 py-2.5 text-[11px] text-fg-muted">
            <span>
              Showing <span className="tabular font-mono text-fg">{filteredCalls.length}</span> of{' '}
              <span className="tabular font-mono text-fg">{calls.length}</span> buffered calls
            </span>
            <span className="font-mono text-[10px] text-fg-muted/60">
              {autoRefresh ? 'auto refresh · 5s' : 'auto refresh paused'}
            </span>
          </div>
        </Card>

        <Card className="flex flex-col">
          <CardHeader className="border-b border-border pb-3">
            <div>
              <CardTitle className="flex items-center gap-2">
                <CardTitleIcon className="h-6 w-6">
                  <Database className="h-3.5 w-3.5" aria-hidden="true" />
                </CardTitleIcon>
                Unified Search cache
              </CardTitle>
              <CardDescription>
                Response cache across the search pipeline. Metrics come from the Prometheus exposition.
              </CardDescription>
            </div>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col gap-4 pt-4">
            <div className="grid grid-cols-2 gap-2">
              <div className="rounded-lg border border-border bg-bg/40 p-3">
                <p className="text-[10px] font-medium uppercase tracking-[0.1em] text-fg-muted/70">
                  Hit rate
                </p>
                <p className="tabular mt-1 text-[22px] font-semibold leading-none tracking-tight text-fg">
                  {metrics ? formatPercent(metrics.cacheHitRate) : '—'}
                </p>
                <p className="mt-1.5 text-[10.5px] text-fg-muted">
                  {metrics ? `${formatNumber(metrics.cacheHits)} / ${formatNumber(metrics.requests)} requests` : 'no metrics yet'}
                </p>
              </div>
              <div className="rounded-lg border border-border bg-bg/40 p-3">
                <p className="text-[10px] font-medium uppercase tracking-[0.1em] text-fg-muted/70">
                  Errors
                </p>
                <p className="tabular mt-1 text-[22px] font-semibold leading-none tracking-tight text-fg">
                  {metrics ? formatNumber(metrics.errors) : '—'}
                </p>
                <p className="mt-1.5 text-[10.5px] text-fg-muted">
                  {metrics ? `${formatPercent(metrics.errorRate)} of search requests` : 'no metrics yet'}
                </p>
              </div>
            </div>

            <div className="space-y-1.5 rounded-lg border border-border bg-bg/40 p-3 text-[11px]">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-fg-muted">
                  <StatusDot tone={cache?.memory_cache_enabled ? 'healthy' : 'neutral'} />
                  Memory cache
                </span>
                <span className="font-mono text-fg">
                  {cache ? (cache.memory_cache_enabled ? 'enabled' : 'off') : '—'}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-fg-muted">
                  <StatusDot tone={cache?.redis_enabled ? 'healthy' : 'neutral'} />
                  Redis backend
                </span>
                <span className="font-mono text-fg">
                  {cache ? (cache.redis_enabled ? 'enabled' : 'not configured') : '—'}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-fg-muted">
                  <StatusDot tone="neutral" />
                  Redis URL
                </span>
                <span className="font-mono text-fg-muted">
                  {cache ? (cache.redis_url_shadowed ? 'shadowed / redacted' : 'unset') : '—'}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-fg-muted">
                  <StatusDot tone="neutral" />
                  Metrics p50 / p95
                </span>
                <span className="font-mono text-fg">
                  {formatMs(metricP50)} / {formatMs(metricP95)}
                </span>
              </div>
            </div>

            <div className="border-t border-border pt-4">
              <div className="mb-1.5 flex items-center gap-1.5">
                <Zap className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                <label htmlFor="prewarm-input" className="text-xs font-medium text-fg">
                  Prewarm by request
                </label>
              </div>
              <p className="mb-2 text-[11px] leading-relaxed text-fg-muted">
                UnifiedSearchRequest JSON (object or array). Same shape as <code className="font-mono">/api/v1/search</code>.
              </p>
              <Textarea
                id="prewarm-input"
                data-testid="prewarm-input"
                value={prewarmText}
                onChange={(event) => setPrewarmText(event.target.value)}
                rows={6}
                placeholder={PREWARM_PLACEHOLDER}
                spellCheck={false}
              />
              <Button
                variant="primary"
                size="sm"
                className="mt-2"
                loading={prewarmBusy}
                onClick={() => {
                  void handlePrewarm()
                }}
                data-testid="prewarm-run"
              >
                <Zap className="h-3.5 w-3.5" aria-hidden="true" />
                Prewarm
              </Button>
              {prewarmResults ? (
                <div className="mt-2.5 space-y-1 rounded-lg border border-border bg-bg/40 p-2.5">
                  <p className="font-mono text-[10px] uppercase tracking-[0.12em] text-fg-muted/70">
                    Results · {prewarmResults.filter((item) => item.status === 'ok').length}/
                    {prewarmResults.length} ok
                  </p>
                  {prewarmResults.length === 0 ? (
                    <p className="text-[11px] text-fg-muted">Gateway returned an empty result list.</p>
                  ) : (
                    prewarmResults.map((item, index) => (
                      <div key={index} className="flex items-start gap-1.5 text-[11px]">
                        <StatusDot
                          tone={item.status === 'ok' ? 'healthy' : 'error'}
                          className="mt-1"
                        />
                        <span
                          className={cn(
                            'break-all font-mono',
                            item.status === 'ok' ? 'text-fg-muted' : 'text-status-error',
                          )}
                        >
                          {item.status === 'ok' ? item.key ?? '(ok)' : item.error ?? 'failed'}
                        </span>
                      </div>
                    ))
                  )}
                </div>
              ) : null}
            </div>

            <div className="border-t border-border pt-4">
              <div className="mb-1.5 flex items-center gap-1.5">
                <Trash2 className="h-3.5 w-3.5 text-status-error" aria-hidden="true" />
                <label htmlFor="invalidate-input" className="text-xs font-medium text-fg">
                  Invalidate one entry
                </label>
              </div>
              <p className="mb-2 text-[11px] leading-relaxed text-fg-muted">
                The body must match what was cached exactly (including <code className="font-mono">options</code>),
                otherwise the cache key will not match.
              </p>
              <Textarea
                id="invalidate-input"
                data-testid="invalidate-input"
                value={invalidateText}
                onChange={(event) => setInvalidateText(event.target.value)}
                rows={6}
                placeholder={INVALIDATE_PLACEHOLDER}
                spellCheck={false}
              />
              <Button
                variant="danger"
                size="sm"
                className="mt-2"
                loading={invalidateBusy}
                onClick={() => {
                  void handleInvalidate()
                }}
                data-testid="invalidate-run"
              >
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                Invalidate
              </Button>
              {invalidatedKey ? (
                <div className="mt-2.5">
                  <p className="mb-1 font-mono text-[10px] uppercase tracking-[0.12em] text-fg-muted/70">
                    Invalidated key
                  </p>
                  <CodeBlock code={invalidatedKey} filename="cache key" copyable maxHeightClass="max-h-24" />
                </div>
              ) : null}
            </div>
          </CardContent>
        </Card>
      </div>
    </div>
  )
}
