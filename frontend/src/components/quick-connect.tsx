'use client'

import { useEffect, useMemo, useState } from 'react'
import { AlertTriangle, Check, Copy, Globe, KeyRound, RefreshCw, Terminal } from 'lucide-react'
import { toast } from 'sonner'
import { getConnectSnippets } from '@/lib/admin'
import { copyText } from '@/lib/clipboard'
import { CLIENT_TABS, DEFAULT_HOST, exposureMeta, type ClientTabDef } from '@/lib/constants'
import type { ConnectSnippets, TokenInfo } from '@/lib/types'
import { cn, errorMessage } from '@/lib/utils'
import { usePrism } from './prism-provider'
import { Badge } from './ui/badge'
import { Button } from './ui/button'
import { CodeBlock } from './ui/code-block'
import { Select } from './ui/input'
import { StatusDot } from './ui/status-dot'

export interface QuickConnectProps {
  /** Preselect a token (used by the "Copy Connect Config" dialog on /keys). */
  initialTokenId?: string | null
  /** Hide the hero heading (when the parent dialog already provides a title). */
  compact?: boolean
}

export function QuickConnect({ initialTokenId, compact = false }: QuickConnectProps) {
  const { tokens, interfaces } = usePrism()
  const [tokenId, setTokenId] = useState<string>(initialTokenId ?? '')
  const [host, setHost] = useState<string>(DEFAULT_HOST)
  const [activeTab, setActiveTab] = useState<string>(CLIENT_TABS[0]?.id ?? 'openclaw')
  const [snippets, setSnippets] = useState<ConnectSnippets | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  const [copiedTab, setCopiedTab] = useState<string | null>(null)
  const [currentHostname, setCurrentHostname] = useState<string | null>(null)

  const liveList = useMemo(() => {
    const active = tokens.filter((item) => !item.revoked)
    return [...active].sort((a, b) => {
      const rank = (item: TokenInfo) => (item.kind === 'client' ? 0 : 1)
      return rank(a) - rank(b)
    })
  }, [tokens])

  // When locked to a specific entry (from the Keys connect dialog), keep the
  // selector pinned to it; otherwise offer every active entry, client first.
  const choices = useMemo(() => {
    if (!initialTokenId) return liveList
    return liveList.filter((item) => item.id === initialTokenId)
  }, [initialTokenId, liveList])

  useEffect(() => {
    if (!initialTokenId) {
      if (!tokenId && liveList.length > 0) setTokenId(liveList[0]!.id)
      return
    }
    setTokenId(initialTokenId)
  }, [initialTokenId, liveList, tokenId])

  useEffect(() => {
    if (typeof window === 'undefined') return
    const hostname = window.location.hostname
    if (hostname && hostname !== 'localhost' && hostname !== DEFAULT_HOST) setCurrentHostname(hostname)
  }, [])

  const hostOptions = useMemo(() => {
    const options: Array<{ value: string; label: string }> = [
      { value: DEFAULT_HOST, label: '127.0.0.1 · loopback' },
    ]
    const seen = new Set<string>([DEFAULT_HOST])
    for (const iface of interfaces) {
      if (!iface.ip || seen.has(iface.ip) || iface.kind === 'docker') continue
      seen.add(iface.ip)
      options.push({ value: iface.ip, label: `${iface.ip} · ${iface.kind} (${iface.name})` })
    }
    if (currentHostname && !seen.has(currentHostname)) {
      seen.add(currentHostname)
      options.push({ value: currentHostname, label: `${currentHostname} · current host` })
    }
    return options
  }, [currentHostname, interfaces])

  useEffect(() => {
    if (hostOptions.length > 0 && !hostOptions.some((option) => option.value === host)) {
      setHost(hostOptions[0]!.value)
    }
  }, [host, hostOptions])

  useEffect(() => {
    let cancelled = false
    setLoading(true)
    setError(null)
    getConnectSnippets(tokenId || null, host)
      .then((result) => {
        if (cancelled) return
        setSnippets(result)
        setLoading(false)
      })
      .catch((err: unknown) => {
        if (cancelled) return
        setError(errorMessage(err))
        setLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [host, reloadKey, tokenId])

  const picked = choices.find((item) => item.id === tokenId) ?? null
  const mode = snippets?.mode ?? picked?.profile.exposure_mode ?? 'full'
  const modeMeta = exposureMeta(mode)
  const baseUrl = snippets?.base_url ?? `http://${host}:8787`
  const tabDef: ClientTabDef = CLIENT_TABS.find((tab) => tab.id === activeTab) ?? CLIENT_TABS[0]!
  const primary = snippets?.clients[tabDef.key] ?? null
  const alt = tabDef.altKey ? snippets?.clients[tabDef.altKey] ?? null : null

  const handleCopy = async (text: string, what: string, tab?: string) => {
    const ok = await copyText(text)
    if (!ok) {
      toast.error('Copy failed', {
        description: 'Clipboard access was blocked — select the text and copy manually.',
      })
      return
    }
    if (tab) {
      setCopiedTab(tab)
      window.setTimeout(() => setCopiedTab((current) => (current === tab ? null : current)), 1600)
    }
    toast.success(`${what} copied`)
  }

  return (
    <div data-testid="quick-connect" className="flex flex-col gap-4">
      {!compact ? (
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <p className="flex items-center gap-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.18em] text-fg-muted/65">
              <Terminal className="h-3 w-3" aria-hidden="true" />
              Quick Connect
            </p>
            <h2 className="mt-1 text-[17px] font-semibold leading-tight tracking-tight text-fg">
              One URL. One API key. Every agent.
            </h2>
            <p className="mt-1 max-w-xl text-xs leading-relaxed text-fg-muted">
              Pick a token and a reachable host, then copy the ready-to-paste client snippet. Smart
              tokens expose 4 meta-tools plus pinned hot tools instead of the whole catalog.
            </p>
          </div>
          <Badge tone={modeMeta.tone} data-testid="quick-mode-badge" className="h-6 px-2 text-[11px]">
            <StatusDot
              tone={
                modeMeta.tone === 'accent' ? 'healthy' : modeMeta.tone === 'degraded' ? 'degraded' : 'neutral'
              }
            />
            {modeMeta.badge}
          </Badge>
        </div>
      ) : null}

      <div className="grid gap-3 sm:grid-cols-2">
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor="quick-token"
            className="flex items-center gap-1.5 text-xs font-medium text-fg-muted"
          >
            <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />
            Credential
          </label>
          <Select
            id="quick-token"
            data-testid="quick-token-select"
            value={tokenId}
            onChange={(event) => setTokenId(event.target.value)}
            disabled={Boolean(initialTokenId)}
          >
            {choices.length === 0 ? (
              <option value="">No active credentials — create one in Access &amp; Keys</option>
            ) : null}
            {choices.map((item) => (
              <option key={item.id} value={item.id}>
                {item.label} · {item.kind} · {exposureMeta(item.profile.exposure_mode).label}
              </option>
            ))}
          </Select>
        </div>
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor="quick-host"
            className="flex items-center gap-1.5 text-xs font-medium text-fg-muted"
          >
            <Globe className="h-3.5 w-3.5" aria-hidden="true" />
            Host address
          </label>
          <Select
            id="quick-host"
            data-testid="quick-host-select"
            value={host}
            onChange={(event) => setHost(event.target.value)}
          >
            {hostOptions.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </Select>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11px] text-fg-muted">
        <span className="flex items-center gap-1.5">
          <span className="font-mono text-fg-muted/70">base_url</span>
          <code className="rounded-md border border-border bg-bg/60 px-1.5 py-0.5 font-mono text-[11px] text-fg">
            {baseUrl}
          </code>
          <button
            type="button"
            onClick={() => {
              void handleCopy(baseUrl, 'Base URL')
            }}
            aria-label="Copy gateway base URL"
            className="inline-flex h-5 w-5 items-center justify-center rounded text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
          >
            <Copy className="h-3 w-3" aria-hidden="true" />
          </button>
        </span>
        {picked ? (
          <>
            <span className="hidden text-fg-muted/40 sm:inline">·</span>
            <span className="font-mono text-[10px] text-fg-muted/80">{picked.token_masked}</span>
            <span className="hidden text-fg-muted/40 sm:inline">·</span>
            <span>{modeMeta.description}</span>
          </>
        ) : (
          <span>
            No active credential selected — snippets may contain a placeholder until you create one.
          </span>
        )}
      </div>

      <div className="overflow-hidden rounded-xl border border-border bg-bg/40">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-3 py-2">
          <div
            role="tablist"
            aria-label="Client presets"
            data-testid="client-tabs"
            className="flex max-w-full items-center gap-1 overflow-x-auto"
          >
            {CLIENT_TABS.map((tab) => {
              const selected = tab.id === tabDef.id
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  data-testid={`client-tab-${tab.id}`}
                  onClick={() => setActiveTab(tab.id)}
                  className={cn(
                    'inline-flex h-7 shrink-0 items-center rounded-md px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                    selected
                      ? 'bg-elevated text-fg shadow-[inset_0_0_0_1px_var(--border-strong)]'
                      : 'text-fg-muted hover:bg-elevated/60 hover:text-fg',
                  )}
                >
                  {tab.label}
                </button>
              )
            })}
          </div>
          <Button
            variant={primary ? 'primary' : 'secondary'}
            size="sm"
            data-testid="quick-connect-copy"
            disabled={!primary}
            onClick={() => {
              if (primary) void handleCopy(primary.snippet, `${tabDef.label} config`, tabDef.id)
            }}
          >
            {copiedTab === tabDef.id ? (
              <Check className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
            ) : (
              <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            )}
            {copiedTab === tabDef.id ? 'Copied' : `Copy ${tabDef.label}`}
          </Button>
        </div>

        <div className="p-3">
          {loading ? (
            <div data-testid="quick-connect-loading" className="space-y-2">
              <div className="prism-skeleton h-4 w-40 rounded" />
              <div className="prism-skeleton h-36 w-full rounded-lg" />
            </div>
          ) : error ? (
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2.5 text-xs text-status-error"
            >
              <span className="flex items-center gap-2">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                Could not load connect snippets: {error}
              </span>
              <Button variant="secondary" size="sm" onClick={() => setReloadKey((value) => value + 1)}>
                <RefreshCw className="h-3 w-3" aria-hidden="true" />
                Retry
              </Button>
            </div>
          ) : primary ? (
            <div className="space-y-3">
              <CodeBlock
                code={primary.snippet}
                filename={primary.file ?? primary.label ?? tabDef.label}
                copyable={false}
                maxHeightClass="max-h-[260px]"
              />
              {tabDef.id === 'openclaw' && alt ? (
                <div>
                  <p className="mb-1.5 text-[11px] font-medium text-fg-muted">
                    Alternative · raw openclaw.json entry
                  </p>
                  <CodeBlock
                    code={alt.snippet}
                    filename={alt.file ?? 'openclaw.json'}
                    copyTestId="quick-connect-copy-alt"
                    copyLabel="Copy"
                    maxHeightClass="max-h-[160px]"
                  />
                </div>
              ) : null}
            </div>
          ) : (
            <div className="rounded-lg border border-dashed border-border px-4 py-8 text-center">
              <p className="text-[13px] font-medium text-fg">No snippet returned for {tabDef.label}</p>
              <p className="mt-1 text-xs text-fg-muted">
                The gateway did not include the <code className="font-mono">{tabDef.key}</code> preset
                in the connect-snippets response.
              </p>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
