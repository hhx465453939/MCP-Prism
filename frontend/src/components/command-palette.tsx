'use client'

import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import * as DialogPrimitive from '@radix-ui/react-dialog'
import {
  Activity,
  ArrowRight,
  CloudDownload,
  Copy,
  KeyRound,
  LayoutDashboard,
  Radio,
  RefreshCw,
  Search,
  Server,
  Settings,
  Sun,
} from 'lucide-react'
import { toast } from 'sonner'
import { checkUpdate, getConnectSnippets, probeServer } from '@/lib/admin'
import { copyText } from '@/lib/clipboard'
import { DEFAULT_HOST } from '@/lib/constants'
import { formatVersion } from '@/lib/format'
import { errorMessage } from '@/lib/utils'
import { navigate } from './app-link'
import { usePrism } from './prism-provider'
import { useTheme } from './theme-provider'
import { Kbd } from './ui/kbd'

interface CommandItem {
  id: string
  group: 'Navigate' | 'Actions'
  label: string
  hint?: string
  keywords?: string
  icon: ReactNode
  run: () => Promise<void>
}

export interface CommandPaletteProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

const NAV_COMMANDS: Array<{
  id: string
  href: string
  label: string
  hint: string
  keywords: string
  icon: ReactNode
}> = [
  {
    id: 'nav-overview',
    href: '/',
    label: 'Overview & Quick Connect',
    hint: 'Workspace',
    keywords: 'home dashboard quick connect kpi',
    icon: <LayoutDashboard className="h-3.5 w-3.5" aria-hidden="true" />,
  },
  {
    id: 'nav-servers',
    href: '/servers',
    label: 'Servers & Tools',
    hint: 'Workspace',
    keywords: 'mcp stdio remote builtin probe logs playground tools',
    icon: <Server className="h-3.5 w-3.5" aria-hidden="true" />,
  },
  {
    id: 'nav-keys',
    href: '/keys',
    label: 'Access & Keys',
    hint: 'Workspace',
    keywords: 'tokens client admin rotate revoke profile wrapped',
    icon: <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />,
  },
  {
    id: 'nav-activity',
    href: '/activity',
    label: 'Activity & Cache',
    hint: 'Operations',
    keywords: 'calls latency cache prewarm invalidate logs metrics',
    icon: <Activity className="h-3.5 w-3.5" aria-hidden="true" />,
  },
  {
    id: 'nav-settings',
    href: '/settings',
    label: 'Settings & Updates',
    hint: 'Operations',
    keywords: 'update network doctor env vault reload stack rollback',
    icon: <Settings className="h-3.5 w-3.5" aria-hidden="true" />,
  },
]

export function CommandPalette({ open, onOpenChange }: CommandPaletteProps) {
  const { servers, tokens, refreshAll, refreshServers, setUpdateStatus } = usePrism()
  const { theme, toggleTheme } = useTheme()
  const [query, setQuery] = useState('')
  const [activeIndex, setActiveIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement | null>(null)

  useEffect(() => {
    const handler = (event: globalThis.KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        onOpenChange(!open)
      }
    }
    window.addEventListener('keydown', handler)
    return () => window.removeEventListener('keydown', handler)
  }, [open, onOpenChange])

  useEffect(() => {
    if (open) {
      setQuery('')
      setActiveIndex(0)
      const timer = window.setTimeout(() => inputRef.current?.focus(), 20)
      return () => window.clearTimeout(timer)
    }
  }, [open])

  const items = useMemo<CommandItem[]>(() => {
    const copyQuickConnect = async (): Promise<void> => {
      const activeToken =
        tokens.find((token) => !token.revoked && token.kind === 'client') ??
        tokens.find((token) => !token.revoked)
      try {
        const snippets = await getConnectSnippets(activeToken?.id ?? null, DEFAULT_HOST)
        const preferred = ['openclaw-mcporter', 'claude-code', 'cursor', 'codex']
        let picked: { key: string; snippet: string; label?: string } | null = null
        for (const key of preferred) {
          const entry = snippets.clients[key]
          if (entry) {
            picked = { key, snippet: entry.snippet, label: entry.label }
            break
          }
        }
        if (!picked) {
          const first = Object.entries(snippets.clients)[0]
          if (first) {
            picked = { key: first[0], snippet: first[1].snippet, label: first[1].label }
          }
        }
        if (!picked) {
          toast.error('No connect snippet available', {
            description: 'Create an active token first, then try again.',
          })
          return
        }
        const ok = await copyText(picked.snippet)
        if (!ok) {
          toast.error('Copy failed', { description: 'Clipboard access was blocked by the browser.' })
          return
        }
        toast.success('Quick Connect config copied', {
          description: `${picked.label ?? picked.key} · host ${DEFAULT_HOST}`,
        })
      } catch (error) {
        toast.error('Could not build Quick Connect snippet', { description: errorMessage(error) })
      }
    }

    const runUpdateCheck = async (): Promise<void> => {
      try {
        const status = await checkUpdate()
        setUpdateStatus(status)
        if (status.update_available) {
          toast.success(`Update available · ${formatVersion(status.latest_version)}`, {
            description: `Current ${formatVersion(status.current_version)}. Open Settings to apply.`,
          })
        } else {
          toast.success('Gateway is up to date', {
            description: `Current ${formatVersion(status.current_version)}.`,
          })
        }
      } catch (error) {
        toast.error('Update check failed', { description: errorMessage(error) })
      }
    }

    const probeAll = async (): Promise<void> => {
      if (servers.length === 0) {
        toast.info('No servers to probe yet')
        return
      }
      const loadingId = toast.loading(`Probing ${servers.length} servers…`)
      const queue = [...servers]
      let healthy = 0
      const worker = async (): Promise<void> => {
        for (;;) {
          const server = queue.shift()
          if (!server) break
          try {
            const result = await probeServer(server.id)
            if (result.ok) healthy += 1
          } catch {
            // Counted as a failed probe; the summary below reports the total.
          }
        }
      }
      const workers = Array.from({ length: Math.min(4, servers.length) }, () => worker())
      await Promise.all(workers)
      toast.success(`Probe finished · ${healthy}/${servers.length} healthy`, { id: loadingId })
      refreshServers()
    }

    const refreshEverything = async (): Promise<void> => {
      refreshAll()
      toast.success('Refreshing gateway data')
    }

    return [
      ...NAV_COMMANDS.map<CommandItem>((command) => ({
        id: command.id,
        group: 'Navigate',
        label: command.label,
        hint: command.hint,
        keywords: command.keywords,
        icon: command.icon,
        run: async () => {
          navigate(command.href)
        },
      })),
      {
        id: 'action-theme',
        group: 'Actions',
        label: theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme',
        hint: 'Appearance',
        keywords: 'theme dark light appearance toggle',
        icon: <Sun className="h-3.5 w-3.5" aria-hidden="true" />,
        run: async () => {
          toggleTheme()
          toast.success(theme === 'dark' ? 'Light theme enabled' : 'Dark theme enabled')
        },
      },
      {
        id: 'action-copy-connect',
        group: 'Actions',
        label: 'Copy Quick Connect config',
        hint: 'OpenClaw snippet · 127.0.0.1',
        keywords: 'copy connect snippet openclaw mcp config url token',
        icon: <Copy className="h-3.5 w-3.5" aria-hidden="true" />,
        run: copyQuickConnect,
      },
      {
        id: 'action-check-update',
        group: 'Actions',
        label: 'Check for updates',
        hint: 'GitHub Release',
        keywords: 'update upgrade version release check',
        icon: <CloudDownload className="h-3.5 w-3.5" aria-hidden="true" />,
        run: runUpdateCheck,
      },
      {
        id: 'action-probe-all',
        group: 'Actions',
        label: 'Probe all servers',
        hint: `${servers.length} server${servers.length === 1 ? '' : 's'}`,
        keywords: 'probe ping health test all servers',
        icon: <Radio className="h-3.5 w-3.5" aria-hidden="true" />,
        run: probeAll,
      },
      {
        id: 'action-refresh',
        group: 'Actions',
        label: 'Refresh gateway data',
        hint: 'Overview · servers · tokens · update',
        keywords: 'refresh reload sync data',
        icon: <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />,
        run: refreshEverything,
      },
    ]
  }, [refreshAll, refreshServers, servers, setUpdateStatus, theme, toggleTheme, tokens])

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase()
    if (!needle) return items
    return items.filter((item) =>
      `${item.label} ${item.hint ?? ''} ${item.keywords ?? ''} ${item.group}`.toLowerCase().includes(needle),
    )
  }, [items, query])

  const safeIndex = filtered.length === 0 ? 0 : Math.min(activeIndex, filtered.length - 1)
  const activeItem = filtered[safeIndex]
  const activeId = activeItem?.id

  useEffect(() => {
    if (!open || !activeId) return
    document.getElementById(`command-item-${activeId}`)?.scrollIntoView({ block: 'nearest' })
  }, [open, activeId])

  const execute = (item: CommandItem) => {
    onOpenChange(false)
    void item.run().catch((error: unknown) => {
      toast.error('Command failed', { description: errorMessage(error) })
    })
  }

  const move = (delta: number) => {
    if (filtered.length === 0) {
      setActiveIndex(0)
      return
    }
    setActiveIndex((previous) => {
      const current = Math.min(previous, filtered.length - 1)
      return (current + delta + filtered.length) % filtered.length
    })
  }

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      move(1)
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      move(-1)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      if (activeItem) execute(activeItem)
    }
  }

  const groups: Array<'Navigate' | 'Actions'> = ['Navigate', 'Actions']

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="prism-overlay fixed inset-0 z-[70] bg-black/60 backdrop-blur-[3px]" />
        <DialogPrimitive.Content
          data-testid="command-palette"
          aria-label="Command palette"
          className="prism-palette fixed left-1/2 top-[11vh] z-[71] w-[calc(100vw-2rem)] max-w-[640px] -translate-x-1/2 overflow-hidden rounded-xl border border-border-strong bg-surface shadow-2xl shadow-black/50 focus:outline-none"
        >
          <DialogPrimitive.Title className="sr-only">Command palette</DialogPrimitive.Title>
          <DialogPrimitive.Description className="sr-only">
            Search workspaces and run gateway actions
          </DialogPrimitive.Description>

          <div className="flex items-center gap-2.5 border-b border-border px-4">
            <Search className="h-4 w-4 shrink-0 text-fg-muted" aria-hidden="true" />
            <input
              ref={inputRef}
              data-testid="command-input"
              value={query}
              onChange={(event) => {
                setQuery(event.target.value)
                setActiveIndex(0)
              }}
              onKeyDown={handleKeyDown}
              placeholder="Jump to workspace or run a command…"
              aria-label="Search commands"
              autoComplete="off"
              spellCheck={false}
              className="h-12 min-w-0 flex-1 bg-transparent text-[13px] text-fg outline-none placeholder:text-fg-muted/60"
            />
            <Kbd className="hidden sm:inline-flex">Esc</Kbd>
          </div>

          <div
            role="listbox"
            aria-label="Commands"
            className="max-h-[min(56vh,430px)] overflow-y-auto p-2"
          >
            {filtered.length === 0 ? (
              <div className="px-3 py-8 text-center">
                <p className="text-[13px] text-fg">No commands match that search</p>
                <p className="mt-1 text-xs text-fg-muted">Try “servers”, “keys”, “update” or “theme”.</p>
              </div>
            ) : (
              groups.map((group) => {
                const groupItems = filtered.filter((item) => item.group === group)
                if (groupItems.length === 0) return null
                return (
                  <div key={group} className="mb-1 last:mb-0">
                    <p className="px-2 pb-1 pt-2 font-mono text-[10px] font-medium uppercase tracking-[0.16em] text-fg-muted/65">
                      {group}
                    </p>
                    {groupItems.map((item) => {
                      const index = filtered.findIndex((entry) => entry.id === item.id)
                      const selected = index === safeIndex
                      return (
                        <button
                          key={item.id}
                          id={`command-item-${item.id}`}
                          type="button"
                          role="option"
                          aria-selected={selected}
                          data-testid={`command-item-${item.id}`}
                          onMouseEnter={() => setActiveIndex(index)}
                          onClick={() => execute(item)}
                          className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors ${
                            selected ? 'bg-elevated text-fg' : 'text-fg-muted hover:bg-elevated/60 hover:text-fg'
                          }`}
                        >
                          <span
                            className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-md border ${
                              selected
                                ? 'border-accent/30 bg-accent/10 text-accent'
                                : 'border-border bg-surface text-fg-muted'
                            }`}
                          >
                            {item.icon}
                          </span>
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-[13px] font-medium">{item.label}</span>
                            {item.hint ? (
                              <span className="mt-0.5 block truncate text-[11px] text-fg-muted">
                                {item.hint}
                              </span>
                            ) : null}
                          </span>
                          {selected ? (
                            <ArrowRight className="h-3.5 w-3.5 shrink-0 text-fg-muted" aria-hidden="true" />
                          ) : null}
                        </button>
                      )
                    })}
                  </div>
                )
              })
            )}
          </div>

          <div className="flex items-center justify-between gap-3 border-t border-border bg-bg/40 px-4 py-2 font-mono text-[10px] text-fg-muted/75">
            <span className="flex items-center gap-1.5">
              <Kbd>↑</Kbd>
              <Kbd>↓</Kbd>
              <span>navigate</span>
              <Kbd className="ml-1.5">↵</Kbd>
              <span>run</span>
            </span>
            <span className="hidden items-center gap-1.5 sm:flex">
              <Kbd>⌘K</Kbd>
              <span>toggle palette</span>
            </span>
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}
