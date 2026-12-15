'use client'

import { useEffect, useMemo, useState } from 'react'
import {
  Braces,
  Check,
  CircleAlert,
  Copy,
  Play,
  RotateCcw,
  Search,
  Wrench,
} from 'lucide-react'
import { toast } from 'sonner'
import { getStdioTools, getTools, tryTool } from '@/lib/admin'
import { copyText } from '@/lib/clipboard'
import { formatMs } from '@/lib/format'
import type { ServerInfo, ToolDef, TryToolResult } from '@/lib/types'
import { errorMessage, isRecord, prettyJson } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CodeBlock } from '@/components/ui/code-block'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { Input, Textarea } from '@/components/ui/input'
import { Sheet } from '@/components/ui/sheet'
import { StatusDot } from '@/components/ui/status-dot'

function shortName(name: string, serverId: string): string {
  const prefix = `${serverId}__`
  return name.startsWith(prefix) ? name.slice(prefix.length) : name
}

function defaultValueFor(schema: unknown): unknown {
  if (!isRecord(schema)) return ''
  if (schema.default !== undefined) return schema.default
  const rawType = schema.type
  const type = typeof rawType === 'string' ? rawType : Array.isArray(rawType) ? rawType[0] : undefined
  switch (type) {
    case 'string':
      if (Array.isArray(schema.enum) && schema.enum.length > 0) return schema.enum[0]
      return ''
    case 'number':
    case 'integer':
      return 0
    case 'boolean':
      return false
    case 'array':
      return []
    case 'object':
      return {}
    default:
      return ''
  }
}

function buildArgsSkeleton(tool: ToolDef): string {
  const schema = isRecord(tool.inputSchema) ? tool.inputSchema : null
  const properties = schema && isRecord(schema.properties) ? schema.properties : null
  if (!properties) return '{}'
  const required = new Set(
    schema && Array.isArray(schema.required)
      ? schema.required.filter((value): value is string => typeof value === 'string')
      : [],
  )
  const out: Record<string, unknown> = {}
  for (const key of Object.keys(properties)) {
    if (required.has(key)) out[key] = defaultValueFor(properties[key])
  }
  return Object.keys(out).length > 0 ? JSON.stringify(out, null, 2) : '{}'
}

export interface ToolExplorerSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  server: ServerInfo | null
}

export function ToolExplorerSheet({ open, onOpenChange, server }: ToolExplorerSheetProps) {
  const serverId = server?.id ?? null
  const serverKind = server?.kind ?? null
  const [tools, setTools] = useState<ToolDef[]>([])
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  const [query, setQuery] = useState('')
  const [selectedName, setSelectedName] = useState<string | null>(null)
  const [argsText, setArgsText] = useState('{}')
  const [argError, setArgError] = useState<string | null>(null)
  const [running, setRunning] = useState(false)
  const [result, setResult] = useState<TryToolResult | null>(null)
  const [runError, setRunError] = useState<string | null>(null)
  const [copiedName, setCopiedName] = useState(false)

  useEffect(() => {
    if (!open || !serverId || !serverKind) return
    let cancelled = false
    setLoading(true)
    setError(null)
    setTools([])
    setSelectedName(null)
    setArgsText('{}')
    setArgError(null)
    setResult(null)
    setRunError(null)
    setQuery('')
    const load = async () => {
      try {
        let list: ToolDef[]
        if (serverKind === 'stdio') {
          list = await getStdioTools(serverId)
        } else {
          const all = await getTools()
          if (serverKind === 'remote') {
            list = all.filter((tool) => tool.name.startsWith(`${serverId}__`))
          } else {
            list = all.filter(
              (tool) => tool.origin === 'builtin' || tool.name.startsWith(`${serverId}__`),
            )
          }
        }
        if (cancelled) return
        const sorted = [...list].sort((a, b) => a.name.localeCompare(b.name))
        setTools(sorted)
        setLoading(false)
        const first = sorted[0]
        if (first) {
          setSelectedName(first.name)
          setArgsText(buildArgsSkeleton(first))
        }
      } catch (err) {
        if (cancelled) return
        setError(errorMessage(err))
        setLoading(false)
      }
    }
    void load()
    return () => {
      cancelled = true
    }
  }, [open, reloadKey, serverId, serverKind])

  const selectedTool = useMemo(
    () => tools.find((tool) => tool.name === selectedName) ?? null,
    [selectedName, tools],
  )

  const visibleTools = useMemo(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return tools
    return tools.filter((tool) =>
      `${tool.name} ${tool.description ?? ''}`.toLowerCase().includes(needle),
    )
  }, [query, tools])

  const handleSelect = (tool: ToolDef) => {
    setSelectedName(tool.name)
    setArgsText(buildArgsSkeleton(tool))
    setArgError(null)
    setRunError(null)
    setResult(null)
    setCopiedName(false)
  }

  const handleCopyName = async () => {
    if (!selectedTool) return
    const ok = await copyText(selectedTool.name)
    if (!ok) {
      toast.error('Copy failed')
      return
    }
    setCopiedName(true)
    toast.success('Tool name copied')
    window.setTimeout(() => setCopiedName(false), 1600)
  }

  const handleRun = async () => {
    if (!selectedTool || running) return
    const raw = argsText.trim()
    let parsed: unknown = {}
    if (raw) {
      try {
        parsed = JSON.parse(raw)
      } catch (err) {
        setArgError(`Invalid JSON: ${errorMessage(err)}`)
        return
      }
    }
    if (!isRecord(parsed)) {
      setArgError('Arguments must be a JSON object, for example { "query": "hello" }.')
      return
    }
    setArgError(null)
    setRunError(null)
    setResult(null)
    setRunning(true)
    try {
      const response = await tryTool(selectedTool.name, parsed)
      setResult(response)
    } catch (err) {
      setRunError(errorMessage(err))
    } finally {
      setRunning(false)
    }
  }

  const resultText = result
    ? typeof result.result === 'string'
      ? result.result
      : prettyJson(result.result ?? null)
    : ''
  const serverLabel = server ? server.title || server.id : 'Server'

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title={`${serverLabel} · Tool Explorer`}
      description={
        server
          ? `${server.kind} transport · ${loading ? 'loading tools…' : `${tools.length} tool${tools.length === 1 ? '' : 's'}`} · Run Tool proxies through the gateway`
          : 'Tool Explorer'
      }
      widthClass="w-full max-w-[880px]"
      testId="tool-explorer"
      bodyClassName="flex min-h-0 flex-col overflow-hidden md:flex-row"
    >
      <div className="flex max-h-[42vh] w-full shrink-0 flex-col border-b border-border md:max-h-none md:w-[260px] md:border-b-0 md:border-r">
        <div className="shrink-0 space-y-2 border-b border-border p-3">
          <div className="relative">
            <Search
              className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-muted/70"
              aria-hidden="true"
            />
            <Input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Filter tools…"
              aria-label="Filter tools"
              className="h-8 pl-8 text-xs"
            />
          </div>
          <p className="font-mono text-[10px] uppercase tracking-[0.14em] text-fg-muted/65">
            {loading ? 'loading…' : `${visibleTools.length} / ${tools.length} tools`}
          </p>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-2" data-testid="tool-list">
          {loading ? (
            <div className="space-y-2 p-1">
              {Array.from({ length: 8 }).map((_, index) => (
                <Skeleton key={index} className="h-10 w-full rounded-lg" />
              ))}
            </div>
          ) : error ? (
            <div className="p-2">
              <div
                role="alert"
                className="rounded-lg border border-status-error/30 bg-status-error/10 p-2.5 text-[11px] leading-relaxed text-status-error"
              >
                {error}
              </div>
              <Button
                variant="secondary"
                size="sm"
                className="mt-2 w-full"
                onClick={() => setReloadKey((value) => value + 1)}
              >
                <RotateCcw className="h-3 w-3" aria-hidden="true" />
                Retry
              </Button>
            </div>
          ) : tools.length === 0 ? (
            <div className="px-2 py-6 text-center text-xs text-fg-muted">
              This server exposes no tools right now.
            </div>
          ) : visibleTools.length === 0 ? (
            <div className="px-2 py-6 text-center text-xs text-fg-muted">
              No tools match that filter.
            </div>
          ) : (
            <div className="flex flex-col gap-0.5">
              {visibleTools.map((tool) => {
                const selected = tool.name === selectedName
                return (
                  <button
                    key={tool.name}
                    type="button"
                    data-testid="tool-item"
                    title={tool.name}
                    onClick={() => handleSelect(tool)}
                    className={`flex w-full flex-col gap-0.5 rounded-lg px-2.5 py-2 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50 ${
                      selected
                        ? 'bg-elevated text-fg shadow-[inset_0_0_0_1px_var(--border)]'
                        : 'text-fg-muted hover:bg-elevated/60 hover:text-fg'
                    }`}
                  >
                    <span className="flex items-center gap-1.5 truncate font-mono text-[11.5px] font-medium">
                      {selected ? (
                        <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent" aria-hidden="true" />
                      ) : (
                        <Wrench className="h-3 w-3 shrink-0 opacity-60" aria-hidden="true" />
                      )}
                      <span className="truncate">{shortName(tool.name, serverId ?? '')}</span>
                    </span>
                    {tool.description ? (
                      <span className="line-clamp-1 pl-4 text-[11px] leading-snug text-fg-muted/80">
                        {tool.description}
                      </span>
                    ) : null}
                  </button>
                )
              })}
            </div>
          )}
        </div>
      </div>

      <div className="min-h-0 min-w-0 flex-1 overflow-y-auto p-4">
        {loading ? (
          <div className="space-y-3">
            <Skeleton className="h-6 w-48" />
            <Skeleton className="h-4 w-full" />
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-28 w-full rounded-lg" />
            <Skeleton className="h-32 w-full rounded-lg" />
          </div>
        ) : !selectedTool ? (
          <EmptyState
            icon={<Wrench className="h-4 w-4" aria-hidden="true" />}
            title="Select a tool to inspect it"
            description="Pick a tool from the list to view its description and input schema, then edit JSON arguments and run it through the gateway."
          />
        ) : (
          <div className="flex flex-col gap-4">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-[15px] font-semibold tracking-tight text-fg">
                  {shortName(selectedTool.name, serverId ?? '')}
                </h3>
                {selectedTool.origin ? (
                  <Badge tone="neutral" className="font-mono">
                    {selectedTool.origin}
                  </Badge>
                ) : null}
                <Button
                  variant="ghost"
                  size="sm"
                  className="ml-auto h-7 px-2"
                  data-testid="tool-copy-name"
                  onClick={() => {
                    void handleCopyName()
                  }}
                >
                  {copiedName ? (
                    <Check className="h-3 w-3 text-accent" aria-hidden="true" />
                  ) : (
                    <Copy className="h-3 w-3" aria-hidden="true" />
                  )}
                  {copiedName ? 'Copied' : 'Copy name'}
                </Button>
              </div>
              <p
                data-testid="tool-full-name"
                className="mt-1 break-all font-mono text-[11px] text-fg-muted"
              >
                {selectedTool.name}
              </p>
              <p className="mt-3 whitespace-pre-wrap rounded-lg border border-border bg-bg/40 p-3 text-xs leading-relaxed text-fg-muted">
                {selectedTool.description?.trim() || 'No description was provided by this server.'}
              </p>
            </div>

            <div>
              <p className="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-fg-muted">
                <Braces className="h-3.5 w-3.5" aria-hidden="true" />
                Input schema
              </p>
              <CodeBlock
                code={
                  selectedTool.inputSchema == null
                    ? '(no input schema declared)'
                    : prettyJson(selectedTool.inputSchema)
                }
                filename="inputSchema"
                copyable={false}
                maxHeightClass="max-h-52"
              />
            </div>

            <div>
              <div className="mb-1.5 flex items-center justify-between gap-2">
                <label htmlFor="tool-args" className="flex items-center gap-1.5 text-xs font-medium text-fg-muted">
                  <Play className="h-3.5 w-3.5" aria-hidden="true" />
                  Arguments (JSON)
                </label>
                <Button
                  variant="ghost"
                  size="sm"
                  className="h-6 px-2 text-[11px]"
                  onClick={() => {
                    setArgsText(buildArgsSkeleton(selectedTool))
                    setArgError(null)
                  }}
                >
                  <RotateCcw className="h-3 w-3" aria-hidden="true" />
                  Reset from schema
                </Button>
              </div>
              <Textarea
                id="tool-args"
                data-testid="tool-args"
                value={argsText}
                onChange={(event) => {
                  setArgsText(event.target.value)
                  if (argError) setArgError(null)
                }}
                rows={8}
                spellCheck={false}
                aria-invalid={argError ? true : undefined}
                placeholder='{ "query": "hello" }'
              />
              {argError ? (
                <p role="alert" className="mt-1.5 flex items-start gap-1.5 text-[11px] text-status-error">
                  <CircleAlert className="mt-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
                  {argError}
                </p>
              ) : (
                <p className="mt-1.5 text-[11px] text-fg-muted/80">
                  Sends <code className="font-mono">POST /api/v1/admin/tools/try</code> with the exact
                  tool name above. Empty text runs with <code className="font-mono">{'{}'}</code>.
                </p>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="primary"
                size="md"
                data-testid="tool-run"
                loading={running}
                onClick={() => {
                  void handleRun()
                }}
              >
                <Play className="h-3.5 w-3.5" aria-hidden="true" />
                {running ? 'Running…' : 'Run Tool'}
              </Button>
              {result ? (
                <span className="text-[11px] text-fg-muted">
                  Last run {result.ok ? 'succeeded' : 'failed'} in {formatMs(result.duration_ms)}
                </span>
              ) : null}
            </div>

            {runError ? (
              <div
                role="alert"
                data-testid="tool-run-error"
                className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2.5 text-xs leading-relaxed text-status-error"
              >
                <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span>Run request failed: {runError}</span>
              </div>
            ) : null}

            {result ? (
              <div
                data-testid="tool-run-result"
                className="overflow-hidden rounded-lg border border-border bg-bg/40"
              >
                <div className="flex items-center justify-between gap-2 border-b border-border bg-surface/60 px-3 py-2">
                  <span className="flex items-center gap-2 text-xs font-medium text-fg">
                    <StatusDot tone={result.ok ? 'healthy' : 'error'} />
                    {result.ok ? 'Run succeeded' : 'Run failed'}
                  </span>
                  <span className="tabular font-mono text-[11px] text-fg-muted">
                    {formatMs(result.duration_ms)}
                  </span>
                </div>
                <div className="p-3">
                  {result.error ? (
                    <p className="mb-2 whitespace-pre-wrap break-words font-mono text-[11.5px] leading-relaxed text-status-error">
                      {result.error}
                    </p>
                  ) : null}
                  {resultText ? (
                    <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words font-mono text-[11.5px] leading-relaxed text-fg/90">
                      {resultText}
                    </pre>
                  ) : !result.error ? (
                    <p className="text-xs text-fg-muted">(empty result)</p>
                  ) : null}
                </div>
              </div>
            ) : null}
          </div>
        )}
      </div>
    </Sheet>
  )
}
