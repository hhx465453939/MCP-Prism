'use client'

import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { usePathname } from 'next/navigation'
import {
  Activity,
  ArrowUpRight,
  KeyRound,
  LayoutDashboard,
  Loader2,
  LogOut,
  Menu,
  Search,
  Server,
  Settings,
  ShieldCheck,
  X,
} from 'lucide-react'
import { toast } from 'sonner'
import {
  ApiError,
  UNAUTHORIZED_EVENT,
  fetchSession,
  getStoredToken,
  setStoredToken,
} from '@/lib/api'
import { formatVersion } from '@/lib/format'
import type { SessionInfo } from '@/lib/types'
import { cn, errorMessage } from '@/lib/utils'
import { BrandLockup, BrandMark } from './brand'
import { CommandPalette } from './command-palette'
import { LoginGate } from './login-gate'
import { PrismProvider, usePrism } from './prism-provider'
import { ThemeToggle } from './theme-toggle'
import { Kbd } from './ui/kbd'
import { StatusDot, type StatusTone } from './ui/status-dot'
import { Tooltip } from './ui/tooltip'

const NAV_GROUPS = [
  {
    label: 'Workspace',
    items: [
      { href: '/', label: 'Overview', icon: LayoutDashboard, testId: 'nav-overview' },
      { href: '/servers', label: 'Servers & Tools', icon: Server, testId: 'nav-servers' },
      { href: '/keys', label: 'Access & Keys', icon: KeyRound, testId: 'nav-keys' },
    ],
  },
  {
    label: 'Operations',
    items: [
      { href: '/activity', label: 'Activity & Cache', icon: Activity, testId: 'nav-activity' },
      { href: '/settings', label: 'Settings & Updates', icon: Settings, testId: 'nav-settings' },
    ],
  },
] as const

const ALL_NAV = NAV_GROUPS.flatMap((group) => group.items.map((item) => ({ ...item })))

function isActivePath(current: string, href: string): boolean {
  if (href === '/') return current === '/'
  return current === href || current.startsWith(`${href}/`)
}

function SplashScreen() {
  return (
    <div
      data-testid="boot-splash"
      className="prism-dot-grid flex min-h-screen w-full flex-col items-center justify-center gap-4 bg-bg"
    >
      <BrandMark className="h-10 w-10" />
      <div className="flex items-center gap-2 text-xs text-fg-muted">
        <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
        <span>Checking session…</span>
      </div>
    </div>
  )
}

interface StudioLayoutProps {
  children: ReactNode
  session: SessionInfo | null
  onSignOut: () => void
}

function StudioLayout({ children, session, onSignOut }: StudioLayoutProps) {
  const { overview, overviewError, servers, updateStatus } = usePrism()
  const pathname = usePathname() ?? '/'
  const path = pathname.length > 1 && pathname.endsWith('/') ? pathname.slice(0, -1) : pathname
  const [mobileOpen, setMobileOpen] = useState(false)
  const [paletteOpen, setPaletteOpen] = useState(false)

  const activeItem = ALL_NAV.find((item) => isActivePath(path, item.href))
  const pageTitle = activeItem?.label ?? 'Studio'

  useEffect(() => {
    document.title = `${pageTitle} · MCP Prism Studio`
  }, [pageTitle])

  useEffect(() => {
    setMobileOpen(false)
  }, [path])

  const onlineCount = servers.filter((server) => server.online).length
  const totalServers = servers.length
  let gatewayTone: StatusTone = 'neutral'
  let gatewayLabel = 'Connecting…'
  let gatewayPulse = false
  if (overview) {
    if (totalServers > 0) {
      if (onlineCount === totalServers) {
        gatewayTone = 'healthy'
        gatewayLabel = 'Gateway live'
        gatewayPulse = true
      } else if (onlineCount > 0) {
        gatewayTone = 'degraded'
        gatewayLabel = `${onlineCount}/${totalServers} servers live`
        gatewayPulse = true
      } else {
        gatewayTone = 'degraded'
        gatewayLabel = 'Gateway degraded'
      }
    } else if (overview.providers_available > 0 || overview.stdio_online > 0 || servers.length === 0) {
      gatewayTone = 'healthy'
      gatewayLabel = 'Gateway live'
      gatewayPulse = true
    }
  } else if (overviewError) {
    gatewayTone = 'error'
    gatewayLabel = 'Gateway unreachable'
  }

  return (
    <div data-testid="studio-shell" className="min-h-screen bg-bg text-fg">
      <aside
        className={cn(
          'prism-rail-glow fixed inset-y-0 left-0 z-50 flex w-[220px] flex-col border-r border-border transition-transform duration-200 ease-out lg:translate-x-0',
          mobileOpen ? 'translate-x-0' : '-translate-x-full',
        )}
        aria-label="Primary navigation"
      >
        <div className="flex h-14 shrink-0 items-center justify-between gap-2 border-b border-border px-4">
          <a
            href="/"
            className="flex items-center rounded-lg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
            aria-label="MCP Prism Studio home"
          >
            <BrandLockup subtitle="Studio" />
          </a>
          <button
            type="button"
            onClick={() => setMobileOpen(false)}
            aria-label="Close navigation"
            className="flex h-7 w-7 items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-elevated hover:text-fg lg:hidden"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <nav className="flex-1 overflow-y-auto px-2.5 py-3">
          {NAV_GROUPS.map((group) => (
            <div key={group.label} className="mb-4 last:mb-0">
              <p className="px-2 pb-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.18em] text-fg-muted/55">
                {group.label}
              </p>
              <div className="flex flex-col gap-0.5">
                {group.items.map((item) => {
                  const active = isActivePath(path, item.href)
                  const Icon = item.icon
                  return (
                    <a
                      key={item.href}
                      href={item.href}
                      data-testid={item.testId}
                      aria-current={active ? 'page' : undefined}
                      onClick={() => setMobileOpen(false)}
                      className={cn(
                        'group relative flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                        active
                          ? 'bg-elevated font-medium text-fg shadow-[inset_0_0_0_1px_var(--border)]'
                          : 'text-fg-muted hover:bg-elevated/60 hover:text-fg',
                      )}
                    >
                      <Icon
                        className={cn(
                          'h-4 w-4 shrink-0 transition-colors',
                          active ? 'text-accent' : 'text-fg-muted/80 group-hover:text-fg',
                        )}
                        aria-hidden="true"
                      />
                      <span className="truncate">{item.label}</span>
                      {active ? (
                        <span className="ml-auto h-1.5 w-1.5 rounded-full bg-accent" aria-hidden="true" />
                      ) : null}
                    </a>
                  )
                })}
              </div>
            </div>
          ))}
        </nav>

        <div className="shrink-0 border-t border-border p-3">
          <div className="rounded-lg border border-border bg-surface/70 p-3">
            <div className="flex items-center justify-between">
              <span className="font-mono text-[10px] font-medium uppercase tracking-[0.16em] text-fg-muted/65">
                Gateway
              </span>
              <StatusDot tone={gatewayTone} pulse={gatewayPulse} />
            </div>
            <p className="mt-1.5 truncate font-mono text-[11px] text-fg">
              {overview ? `${overview.host}:${overview.port}` : 'connecting…'}
            </p>
            <div className="mt-1 flex items-center justify-between font-mono text-[10px] text-fg-muted/70">
              <span>{overview ? formatVersion(overview.version) : '—'}</span>
              <span className="truncate">{overview?.routing_mode ?? '—'}</span>
            </div>
          </div>
          {session?.label ? (
            <div className="mt-2.5 flex items-center gap-1.5 px-1 text-[11px] text-fg-muted">
              <ShieldCheck className="h-3 w-3 shrink-0 text-accent" aria-hidden="true" />
              <span className="truncate" title={`Signed in as ${session.label}`}>
                {session.label}
              </span>
            </div>
          ) : null}
        </div>
      </aside>

      {mobileOpen ? (
        <button
          type="button"
          aria-label="Close navigation overlay"
          onClick={() => setMobileOpen(false)}
          className="fixed inset-0 z-40 bg-black/60 backdrop-blur-[2px] lg:hidden"
        />
      ) : null}

      <div className="flex min-h-screen flex-col lg:pl-[220px]">
        <header
          data-testid="topbar"
          className="sticky top-0 z-30 flex h-14 shrink-0 items-center gap-2 border-b border-border bg-bg/85 px-4 backdrop-blur-xl lg:px-6"
        >
          <button
            type="button"
            onClick={() => setMobileOpen(true)}
            aria-label="Open navigation"
            data-testid="mobile-menu"
            className="flex h-8 w-8 items-center justify-center rounded-lg text-fg-muted transition-colors hover:bg-elevated hover:text-fg lg:hidden"
          >
            <Menu className="h-4 w-4" aria-hidden="true" />
          </button>

          <div className="flex min-w-0 items-center gap-2">
            <span className="hidden truncate text-[13px] font-medium text-fg sm:inline">{pageTitle}</span>
            <span className="hidden font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/55 md:inline">
              Prism Studio
            </span>
          </div>

          <div className="ml-auto flex items-center gap-1.5">
            <div
              data-testid="gateway-status"
              className="hidden items-center gap-2 rounded-lg border border-border bg-surface px-2.5 py-1.5 sm:flex"
            >
              <StatusDot tone={gatewayTone} pulse={gatewayPulse} />
              <span className="whitespace-nowrap text-[11px] font-medium text-fg">{gatewayLabel}</span>
            </div>

            <Tooltip content="MCP gateway endpoint (Bearer token required)">
              <span
                data-testid="host-port-badge"
                className="hidden items-center gap-1.5 rounded-lg border border-border bg-surface px-2.5 py-1.5 font-mono text-[11px] text-fg-muted md:inline-flex"
              >
                <span className="h-1.5 w-1.5 rounded-full bg-status-neutral" aria-hidden="true" />
                {overview ? `${overview.host}:${overview.port}` : '—'}
              </span>
            </Tooltip>

            {updateStatus?.update_available ? (
              <a
                href="/settings"
                data-testid="update-badge"
                className="inline-flex items-center gap-1 rounded-lg border border-status-degraded/30 bg-status-degraded/10 px-2.5 py-1.5 text-[11px] font-medium text-status-degraded transition-colors hover:bg-status-degraded/15 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
              >
                <ArrowUpRight className="h-3 w-3" aria-hidden="true" />
                <span className="whitespace-nowrap">
                  Update {formatVersion(updateStatus.latest_version)}
                </span>
              </a>
            ) : null}

            <Tooltip content="Command palette">
              <button
                type="button"
                data-testid="command-trigger"
                onClick={() => setPaletteOpen(true)}
                aria-label="Open command palette"
                className="inline-flex h-8 items-center gap-2 rounded-lg border border-border bg-surface px-2.5 text-xs text-fg-muted transition-colors hover:border-border-strong hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
              >
                <Search className="h-3.5 w-3.5" aria-hidden="true" />
                <span className="hidden sm:inline">Search…</span>
                <Kbd className="hidden sm:inline-flex">⌘K</Kbd>
              </button>
            </Tooltip>

            <ThemeToggle />

            <Tooltip content="Sign out of the Studio">
              <button
                type="button"
                data-testid="sign-out"
                onClick={onSignOut}
                aria-label="Sign out"
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-transparent px-2 text-xs text-fg-muted transition-colors hover:border-border hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
              >
                <LogOut className="h-3.5 w-3.5" aria-hidden="true" />
                <span className="hidden lg:inline">Sign out</span>
              </button>
            </Tooltip>
          </div>
        </header>

        <main className="mx-auto w-full max-w-[1360px] flex-1 px-4 py-6 lg:px-8">{children}</main>
      </div>

      <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />
    </div>
  )
}

export function AppShell({ children }: { children: ReactNode }) {
  const [phase, setPhase] = useState<'checking' | 'unauthed' | 'authed'>('checking')
  const [session, setSession] = useState<SessionInfo | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  const handleAuthenticated = useCallback((next: SessionInfo) => {
    setSession(next)
    setNotice(null)
    setPhase('authed')
  }, [])

  const handleSignOut = useCallback(() => {
    setStoredToken('')
    setSession(null)
    setNotice(null)
    setPhase('unauthed')
    toast.success('Signed out')
  }, [])

  useEffect(() => {
    let cancelled = false
    const boot = async () => {
      try {
        const result = await fetchSession()
        if (cancelled) return
        if (result.authenticated && result.kind === 'admin') {
          setSession(result)
          setPhase('authed')
          return
        }
        if (result.authenticated) {
          setStoredToken('')
          setNotice('This browser holds a non-admin token. Sign in with an admin token to open the Studio.')
        } else if (getStoredToken()) {
          setStoredToken('')
          setNotice('Stored token was rejected. Sign in again to continue.')
        }
        setPhase('unauthed')
      } catch (error) {
        if (cancelled) return
        if (error instanceof ApiError && error.status === 401) {
          setStoredToken('')
          setNotice('Stored token was rejected. Sign in again to continue.')
        } else {
          setNotice(`Could not reach the gateway: ${errorMessage(error)}`)
        }
        setPhase('unauthed')
      }
    }
    void boot()
    return () => {
      cancelled = true
    }
  }, [])

  useEffect(() => {
    const onUnauthorized = () => {
      setStoredToken('')
      setSession(null)
      setNotice('Session expired or token revoked. Sign in again to continue.')
      setPhase('unauthed')
    }
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized)
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized)
  }, [])

  if (phase === 'checking') return <SplashScreen />
  if (phase === 'unauthed') return <LoginGate onAuthenticated={handleAuthenticated} notice={notice} />

  return (
    <PrismProvider>
      <StudioLayout session={session} onSignOut={handleSignOut}>
        {children}
      </StudioLayout>
    </PrismProvider>
  )
}
