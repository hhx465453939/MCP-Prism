'use client'

import { useEffect, useMemo, useRef, useState } from 'react'
import {
  CircleAlert,
  Ellipsis,
  Loader2,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  RotateCw,
  ScrollText,
  Search,
  Server,
  Trash2,
  Wrench,
} from 'lucide-react'
import { toast } from 'sonner'
import { deleteServer, probeServer, restartServer } from '@/lib/admin'
import { formatMs, truncate } from '@/lib/format'
import type { ProbeResult, ServerInfo } from '@/lib/types'
import { cn, errorMessage } from '@/lib/utils'
import { LogsSheet } from '@/components/logs-sheet'
import { usePrism } from '@/components/prism-provider'
import { ServerEditorDialog } from '@/components/server-editor-dialog'
import { ToolExplorerSheet } from '@/components/tool-explorer-sheet'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { ConfirmDialog } from '@/components/ui/confirm-dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { Input, Select } from '@/components/ui/input'
import { PageHeader } from '@/components/ui/page-header'
import { StatusDot, type StatusTone } from '@/components/ui/status-dot'
import { Tooltip } from '@/components/ui/tooltip'

type KindFilter = 'all' | 'stdio' | 'remote' | 'builtin'
type StatusFilter = 'all' | 'online' | 'error' | 'offline'

const KIND_FILTERS: Array<{ value: KindFilter; label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'stdio', label: 'stdio' },
  { value: 'remote', label: 'remote' },
  { value: 'builtin', label: 'builtin' },
]

const ICON_ACTION =
  'flex h-7 w-7 items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50 disabled:pointer-events-none disabled:opacity-40'

function serverStatus(server: ServerInfo): { tone: StatusTone; label: string } {
  if (server.enabled === false) return { tone: 'neutral', label: 'Disabled' }
  if (server.online) {
    if (server.kind === 'remote') return { tone: 'healthy', label: 'Indexed' }
    if (server.kind === 'builtin') return { tone: 'healthy', label: 'Built in' }
    return { tone: 'healthy', label: 'Online' }
  }
  if (server.error_summary) return { tone: 'error', label: 'Error' }
  if (server.kind === 'remote') return { tone: 'neutral', label: 'Unreachable' }
  return { tone: 'error', label: 'Offline' }
}

function serverDefinition(server: ServerInfo): string {
  if (server.kind === 'remote') return server.url ?? '—'
  if (server.kind === 'stdio') {
    const parts = [server.command, ...(server.args ?? [])].filter(Boolean)
    return parts.length > 0 ? parts.join(' ') : '—'
  }
  return 'compiled into gateway'
}

export default function ServersPage() {
  const {
    servers,
    serversError,
    refreshServers,
    refreshOverview,
  } = usePrism()

  const [search, setSearch] = useState('')
  const [kindFilter, setKindFilter] = useState<KindFilter>('all')
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all')

  const [editorOpen, setEditorOpen] = useState(false)
  const [editorServer, setEditorServer] = useState<ServerInfo | null>(null)
  const [explorerId, setExplorerId] = useState<string | null>(null)
  const [logsId, setLogsId] = useState<string | null>(null)
  const [deleteTarget, setDeleteTarget] = useState<ServerInfo | null>(null)
  const [busy, setBusy] = useState<Record<string, boolean>>({})
  const [probeResults, setProbeResults] = useState<Record<string, ProbeResult>>({})

  const deepLinkDone = useRef(false)

  useEffect(() => {
    if (deepLinkDone.current) return
    const target = new URLSearchParams(window.location.search).get('server')
    if (!target) {
      deepLinkDone.current = true
      return
    }
    if (servers.some((server) => server.id === target)) {
      deepLinkDone.current = true
      setExplorerId(target)
    }
  }, [servers])

  const explorerServer = explorerId ? servers.find((server) => server.id === explorerId) ?? null : null
  const logsServer = logsId ? servers.find((server) => server.id === logsId) ?? null : null

  const counts = useMemo<Record<KindFilter, number>>(
    () => ({
      all: servers.length,
      stdio: servers.filter((server) => server.kind === 'stdio').length,
      remote: servers.filter((server) => server.kind === 'remote').length,
      builtin: servers.filter((server) => server.kind === 'builtin').length,
    }),
    [servers],
  )

  const filtered = useMemo(() => {
    const needle = search.trim().toLowerCase()
    return servers.filter((server) => {
      if (kindFilter !== 'all' && server.kind !== kindFilter) return false
      const status = serverStatus(server)
      if (statusFilter === 'online' && status.tone !== 'healthy') return false
      if (statusFilter === 'error' && status.tone !== 'error') return false
      if (statusFilter === 'offline' && status.tone !== 'error' && status.tone !== 'neutral') return false
      if (!needle) return true
      return [server.id, server.title ?? '', server.category ?? '', server.url ?? '', server.command ?? '', server.transport ?? '']
        .join(' ')
        .toLowerCase()
        .includes(needle)
    })
  }, [kindFilter, search, servers, statusFilter])

  const markBusy = (key: string, value: boolean) => {
    setBusy((previous) => {
      const next = { ...previous }
      if (value) next[key] = true
      else delete next[key]
      return next
    })
  }

  const openCreate = () => {
    setEditorServer(null)
    setEditorOpen(true)
  }

  const openEdit = (server: ServerInfo) => {
    setEditorServer(server)
    setEditorOpen(true)
  }

  const handleProbe = async (server: ServerInfo) => {
    const key = `${server.id}:probe`
    if (busy[key]) return
    markBusy(key, true)
    try {
      const result = await probeServer(server.id)
      setProbeResults((previous) => ({ ...previous, [server.id]: result }))
      if (result.ok) {
        toast.success(`Probe ok · ${server.title || server.id}`, {
          description: `${result.tool_count ?? server.tool_count} tools · ${formatMs(result.latency_ms)}`,
        })
      } else {
        toast.error(`Probe failed · ${server.title || server.id}`, {
          description: result.error ?? 'The server did not answer.',
        })
      }
      refreshServers()
    } catch (err) {
      toast.error('Probe request failed', { description: errorMessage(err) })
    } finally {
      markBusy(key, false)
    }
  }

  const handleRestart = async (server: ServerInfo) => {
    const key = `${server.id}:restart`
    if (busy[key]) return
    markBusy(key, true)
    try {
      await restartServer(server.id)
      toast.success(`Restarted ${server.title || server.id}`, {
        description: 'Only this provider was restarted — other servers were untouched.',
      })
      refreshServers()
    } catch (err) {
      toast.error('Restart failed', { description: errorMessage(err) })
    } finally {
      markBusy(key, false)
    }
  }

  const clearFilters = () => {
    setSearch('')
    setKindFilter('all')
    setStatusFilter('all')
  }

  const hasFilters = search.trim().length > 0 || kindFilter !== 'all' || statusFilter !== 'all'

  return (
    <div data-testid="page-servers" className="flex flex-col gap-5">
      <PageHeader
        eyebrow="Workspace"
        title="Servers &amp; Tools"
        description="Every stdio, remote and built-in MCP server in one table. Probe, restart, inspect logs, or click a row to explore its tools and run a test call."
        actions={
          <>
            <Button variant="secondary" size="sm" onClick={refreshServers} data-testid="servers-refresh">
              <RefreshCw className={cn('h-3.5 w-3.5', servers.length === 0 && 'animate-spin')} aria-hidden="true" />
              Refresh
            </Button>
            <Button variant="primary" size="sm" onClick={openCreate} data-testid="add-server">
              <Plus className="h-3.5 w-3.5" aria-hidden="true" />
              Add server
            </Button>
          </>
        }
      />

      <Card className="overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border p-3.5">
          <div className="flex flex-wrap items-center gap-2">
            <div
              role="tablist"
              aria-label="Filter servers by kind"
              className="inline-flex h-8 items-center rounded-lg border border-border bg-bg/40 p-0.5"
            >
              {KIND_FILTERS.map((filter) => {
                const active = kindFilter === filter.value
                return (
                  <button
                    key={filter.value}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-testid={`kind-filter-${filter.value}`}
                    onClick={() => setKindFilter(filter.value)}
                    className={cn(
                      'inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                      active ? 'bg-elevated text-fg shadow-[inset_0_0_0_1px_var(--border)]' : 'text-fg-muted hover:text-fg',
                    )}
                  >
                    {filter.label}
                    <span className="tabular font-mono text-[10px] text-fg-muted/70">{counts[filter.value]}</span>
                  </button>
                )
              })}
            </div>
            <Select
              value={statusFilter}
              onChange={(event) => setStatusFilter(event.target.value as StatusFilter)}
              wrapperClassName="w-[150px]"
              className="h-8 text-xs"
              aria-label="Filter servers by status"
              data-testid="status-filter"
            >
              <option value="all">All statuses</option>
              <option value="online">Healthy only</option>
              <option value="error">Errors / offline</option>
              <option value="offline">Offline / disabled</option>
            </Select>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative w-[220px]">
              <Search
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-muted/70"
                aria-hidden="true"
              />
              <Input
                value={search}
                onChange={(event) => setSearch(event.target.value)}
                placeholder="Search id, title, url…"
                aria-label="Search servers"
                data-testid="server-search"
                className="h-8 pl-8 text-xs"
              />
            </div>
            {hasFilters ? (
              <Button variant="ghost" size="sm" onClick={clearFilters} data-testid="clear-filters">
                Clear
              </Button>
            ) : null}
          </div>
        </div>

        {serversError && servers.length === 0 ? (
          <div className="p-4">
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2.5 text-xs text-status-error"
            >
              <span className="flex items-center gap-2">
                <CircleAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                Could not load servers: {serversError}
              </span>
              <Button variant="secondary" size="sm" onClick={refreshServers}>
                Retry
              </Button>
            </div>
          </div>
        ) : servers.length === 0 && !serversError ? (
          <div className="p-4">
            <div className="space-y-2">
              {Array.from({ length: 5 }).map((_, index) => (
                <Skeleton key={index} className="h-10 w-full rounded-lg" />
              ))}
            </div>
          </div>
        ) : filtered.length === 0 ? (
          <div className="p-4">
            <EmptyState
              icon={<Server className="h-4 w-4" aria-hidden="true" />}
              title={servers.length === 0 ? 'No MCP servers registered' : 'No servers match these filters'}
              description={
                servers.length === 0
                  ? 'Add a stdio child process or a remote HTTP endpoint to start exposing tools.'
                  : 'Adjust the search box, kind tab or status filter to see more of the fleet.'
              }
              action={
                servers.length === 0 ? (
                  <Button variant="primary" size="sm" onClick={openCreate}>
                    <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                    Add server
                  </Button>
                ) : (
                  <Button variant="secondary" size="sm" onClick={clearFilters}>
                    Clear filters
                  </Button>
                )
              }
            />
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[960px] border-collapse text-left">
              <thead>
                <tr className="border-b border-border bg-bg/30">
                  <th className="px-4 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Server
                  </th>
                  <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Transport
                  </th>
                  <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Status
                  </th>
                  <th className="px-3 py-2 text-right font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Tools
                  </th>
                  <th className="px-3 py-2 text-right font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Latency
                  </th>
                  <th className="px-3 py-2 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Last error
                  </th>
                  <th className="px-4 py-2 text-right font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                    Actions
                  </th>
                </tr>
              </thead>
              <tbody>
                {filtered.map((server) => {
                  const status = serverStatus(server)
                  const probe = probeResults[server.id]
                  const latency = probe?.latency_ms ?? server.latency_ms
                  const toolCount = probe?.tool_count ?? server.tool_count
                  const errorSummary = probe?.error ?? server.error_summary
                  const managed = server.kind === 'stdio' || server.kind === 'remote'
                  const canRestart = server.kind === 'stdio'
                  const probeBusy = Boolean(busy[`${server.id}:probe`])
                  const restartBusy = Boolean(busy[`${server.id}:restart`])
                  return (
                    <tr
                      key={server.id}
                      data-testid="server-row"
                      data-server-id={server.id}
                      onClick={() => setExplorerId(server.id)}
                      className="group cursor-pointer border-b border-border/70 transition-colors last:border-b-0 hover:bg-elevated/40"
                    >
                      <td className="px-4 py-3">
                        <div className="flex items-start gap-2.5">
                          <StatusDot tone={status.tone} className="mt-1.5" />
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="truncate text-[13px] font-medium text-fg">
                                {server.title || server.id}
                              </span>
                              {server.category ? (
                                <Badge tone="muted" className="text-[10px]">
                                  {server.category}
                                </Badge>
                              ) : null}
                            </div>
                            <div className="mt-0.5 flex flex-wrap items-center gap-1.5 font-mono text-[10.5px] text-fg-muted/80">
                              <span>{server.id}</span>
                              <span className="text-fg-muted/35">·</span>
                              <span className="max-w-[360px] truncate" title={serverDefinition(server)}>
                                {serverDefinition(server)}
                              </span>
                            </div>
                          </div>
                        </div>
                      </td>
                      <td className="px-3 py-3">
                        <Badge tone="outline" className="font-mono lowercase">
                          {server.transport || server.kind}
                        </Badge>
                      </td>
                      <td className="px-3 py-3">
                        <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-xs text-fg-muted">
                          <StatusDot tone={status.tone} />
                          <span className="text-fg">{status.label}</span>
                        </span>
                      </td>
                      <td className="tabular px-3 py-3 text-right font-mono text-xs text-fg">
                        {toolCount}
                      </td>
                      <td className="tabular px-3 py-3 text-right font-mono text-xs text-fg-muted">
                        {formatMs(latency)}
                      </td>
                      <td className="max-w-[180px] px-3 py-3">
                        <span
                          className={cn(
                            'block truncate text-xs',
                            errorSummary ? 'text-status-error' : 'text-fg-muted/45',
                          )}
                          title={errorSummary ?? undefined}
                        >
                          {errorSummary ? truncate(errorSummary, 64) : '—'}
                        </span>
                      </td>
                      <td className="px-3 py-3" onClick={(event) => event.stopPropagation()}>
                        <div className="flex items-center justify-end gap-0.5">
                          {managed ? (
                            <>
                              <Tooltip content="Probe (initialize + tools/list)">
                                <button
                                  type="button"
                                  aria-label={`Probe ${server.id}`}
                                  data-testid={`probe-${server.id}`}
                                  onClick={() => {
                                    void handleProbe(server)
                                  }}
                                  disabled={probeBusy}
                                  className={ICON_ACTION}
                                >
                                  {probeBusy ? (
                                    <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                                  ) : (
                                    <Play className="h-3.5 w-3.5" aria-hidden="true" />
                                  )}
                                </button>
                              </Tooltip>
                              {canRestart ? (
                                <Tooltip content="Restart this provider only">
                                  <button
                                    type="button"
                                    aria-label={`Restart ${server.id}`}
                                    data-testid={`restart-${server.id}`}
                                    onClick={() => {
                                      void handleRestart(server)
                                    }}
                                    disabled={restartBusy}
                                    className={ICON_ACTION}
                                  >
                                    {restartBusy ? (
                                      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                                    ) : (
                                      <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />
                                    )}
                                  </button>
                                </Tooltip>
                              ) : null}
                              <Tooltip content="View stderr logs">
                                <button
                                  type="button"
                                  aria-label={`Logs for ${server.id}`}
                                  data-testid={`logs-${server.id}`}
                                  onClick={() => setLogsId(server.id)}
                                  className={ICON_ACTION}
                                >
                                  <ScrollText className="h-3.5 w-3.5" aria-hidden="true" />
                                </button>
                              </Tooltip>
                              <Tooltip content="Edit configuration">
                                <button
                                  type="button"
                                  aria-label={`Edit ${server.id}`}
                                  data-testid={`edit-${server.id}`}
                                  onClick={() => openEdit(server)}
                                  className={ICON_ACTION}
                                >
                                  <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
                                </button>
                              </Tooltip>
                            </>
                          ) : (
                            <Tooltip content="Builtin server — managed in gateway code">
                              <button
                                type="button"
                                aria-label={`Explore builtin ${server.id}`}
                                onClick={() => {
                                  /* row click opens the explorer; keep a keyboard-reachable action too */
                                  setExplorerId(server.id)
                                }}
                                className={ICON_ACTION}
                              >
                                <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                              </button>
                            </Tooltip>
                          )}
                          <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                              <button
                                type="button"
                                aria-label={`More actions for ${server.id}`}
                                data-testid={`more-${server.id}`}
                                className={ICON_ACTION}
                              >
                                <Ellipsis className="h-3.5 w-3.5" aria-hidden="true" />
                              </button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end">
                              <DropdownMenuItem onSelect={() => setExplorerId(server.id)}>
                                <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                                Explore tools
                              </DropdownMenuItem>
                              {managed ? (
                                <DropdownMenuItem onSelect={() => openEdit(server)}>
                                  <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
                                  Edit server
                                </DropdownMenuItem>
                              ) : null}
                              {managed ? (
                                <>
                                  <DropdownMenuSeparator />
                                  <DropdownMenuItem
                                    className="text-status-error data-[highlighted]:bg-status-error/10"
                                    onSelect={() => setDeleteTarget(server)}
                                  >
                                    <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                                    Remove server
                                  </DropdownMenuItem>
                                </>
                              ) : null}
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </div>
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-bg/20 px-4 py-2.5 text-[11px] text-fg-muted">
          <span>
            Showing <span className="tabular font-mono text-fg">{filtered.length}</span> of{' '}
            <span className="tabular font-mono text-fg">{servers.length}</span> servers · click a row to
            open Tool Explorer
          </span>
          <span className="font-mono text-[10px] text-fg-muted/60">
            {counts.stdio} stdio · {counts.remote} remote · {counts.builtin} builtin
          </span>
        </div>
      </Card>

      <ServerEditorDialog
        open={editorOpen}
        onOpenChange={setEditorOpen}
        server={editorServer}
        onSaved={() => {
          refreshServers()
          refreshOverview()
        }}
      />

      <ToolExplorerSheet
        open={Boolean(explorerServer)}
        onOpenChange={(open) => {
          if (!open) setExplorerId(null)
        }}
        server={explorerServer}
      />

      <LogsSheet
        open={Boolean(logsServer)}
        onOpenChange={(open) => {
          if (!open) setLogsId(null)
        }}
        server={logsServer}
      />

      <ConfirmDialog
        open={Boolean(deleteTarget)}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null)
        }}
        title={`Remove ${deleteTarget?.title || deleteTarget?.id || 'server'}?`}
        description="The provider is stopped and removed from its config file. Other providers are untouched; the change is persisted."
        confirmLabel="Remove server"
        tone="danger"
        onConfirm={async () => {
          if (!deleteTarget) return false
          const target = deleteTarget
          try {
            await deleteServer(target.id)
            toast.success('Server removed', { description: target.id })
            setDeleteTarget(null)
            refreshServers()
            refreshOverview()
            return true
          } catch (err) {
            toast.error('Remove failed', { description: errorMessage(err) })
            return false
          }
        }}
      >
        <div className="rounded-lg border border-status-error/25 bg-status-error/[0.06] px-3 py-2.5 text-xs leading-relaxed text-fg-muted">
          Removing <code className="font-mono text-fg">{deleteTarget?.id}</code> disconnects its tools
          from the gateway immediately. You can re-add it later with the same id.
        </div>
      </ConfirmDialog>
    </div>
  )
}
