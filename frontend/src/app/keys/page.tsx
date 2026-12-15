'use client'

import { useState, type FormEvent } from 'react'
import {
  CircleAlert,
  Copy,
  KeyRound,
  KeySquare,
  Plus,
  RefreshCw,
  RotateCw,
  SlidersHorizontal,
  Trash2,
} from 'lucide-react'
import { toast } from 'sonner'
import {
  getWrappedKeys,
  issueWrappedKey,
  revokeToken,
  revokeWrappedKey,
  rotateToken,
  rotateWrappedKey,
} from '@/lib/admin'
import { GRACE_OPTIONS, exposureMeta } from '@/lib/constants'
import { formatDateTime, formatDurationSeconds, formatRelative, formatShortDateTime } from '@/lib/format'
import { usePolled } from '@/lib/hooks'
import type { KeyRecord, TokenInfo } from '@/lib/types'
import { cn, errorMessage } from '@/lib/utils'
import { ConnectDialog } from '@/components/connect-dialog'
import { usePrism } from '@/components/prism-provider'
import { TokenCreateDialog, TokenProfileSheet } from '@/components/token-editor'
import { TokenSecretDialog, type TokenSecret } from '@/components/token-secret-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { ConfirmDialog } from '@/components/ui/confirm-dialog'
import { Modal } from '@/components/ui/dialog'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { Field, Input, Select } from '@/components/ui/input'
import { PageHeader } from '@/components/ui/page-header'
import { StatusDot } from '@/components/ui/status-dot'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Tooltip } from '@/components/ui/tooltip'

interface TokenCardProps {
  token: TokenInfo
  serversCount: number
  isLastAdmin: boolean
  onConnect: () => void
  onEdit: () => void
  onRotate: () => void
  onRevoke: () => void
}

function TokenCard({
  token,
  serversCount,
  isLastAdmin,
  onConnect,
  onEdit,
  onRotate,
  onRevoke,
}: TokenCardProps) {
  const meta = exposureMeta(token.profile.exposure_mode)
  const dead = token.revoked
  const scope = token.profile.allowed_providers
  const pinned = token.profile.pinned_tools
  const isAdmin = token.kind === 'admin'
  const blockedRevoke = isLastAdmin && !dead
  const modeTone = meta.tone === 'accent' ? 'healthy' : meta.tone === 'degraded' ? 'degraded' : 'neutral'

  return (
    <Card
      data-testid="token-card"
      className={cn(
        'flex flex-col overflow-hidden transition-colors hover:border-border-strong',
        dead && 'opacity-65',
      )}
    >
      <div className="flex items-start justify-between gap-3 px-4 pt-4">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-border bg-elevated text-fg-muted">
              <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />
            </span>
            <h3 className="truncate text-[14px] font-semibold tracking-tight text-fg">{token.label}</h3>
            {isAdmin ? <Badge tone="neutral">admin</Badge> : null}
            {dead ? (
              <Badge tone="error">Revoked</Badge>
            ) : token.grace_until ? (
              <Badge tone="degraded">Grace until {formatShortDateTime(token.grace_until)}</Badge>
            ) : (
              <Badge tone="accent">
                <StatusDot tone="healthy" />
                Active
              </Badge>
            )}
          </div>
          <p className="ml-0.5 mt-2 break-all font-mono text-[11.5px] text-fg-muted">
            {token.token_masked}
          </p>
        </div>
        <Badge tone={meta.tone} className="h-6 shrink-0 px-2" data-testid="token-mode">
          <StatusDot tone={modeTone} />
          {meta.badge}
        </Badge>
      </div>

      <div className="grid grid-cols-2 gap-x-4 gap-y-3 px-4 py-4 text-[11px]">
        <div className="min-w-0">
          <p className="text-fg-muted/70">Server scope</p>
          <p className="mt-1 text-fg">
            {scope === null
              ? 'All servers'
              : `${scope.length} of ${serversCount > 0 ? serversCount : '—'} servers`}
          </p>
          {scope && scope.length > 0 ? (
            <div className="mt-1.5 flex flex-wrap gap-1">
              {scope.slice(0, 3).map((id) => (
                <span
                  key={id}
                  className="rounded border border-border bg-bg/50 px-1.5 py-0.5 font-mono text-[10px] text-fg-muted"
                >
                  {id}
                </span>
              ))}
              {scope.length > 3 ? (
                <span className="self-center font-mono text-[10px] text-fg-muted/70">
                  +{scope.length - 3}
                </span>
              ) : null}
            </div>
          ) : null}
        </div>
        <div className="min-w-0">
          <p className="text-fg-muted/70">Pinned tools</p>
          <div className="mt-1 flex items-center gap-1.5 text-fg">
            {pinned.length > 0 ? (
              <>
                <span className="tabular font-mono">{pinned.length}</span>
                <span className="truncate font-mono text-[10.5px] text-fg-muted">{pinned[0]}</span>
              </>
            ) : (
              <span className="text-fg-muted/70">None</span>
            )}
          </div>
        </div>
        <div className="min-w-0">
          <p className="text-fg-muted/70">Last used</p>
          <p
            className="mt-1 text-fg"
            title={token.last_used_at ? formatDateTime(token.last_used_at) : undefined}
          >
            {token.last_used_at ? formatRelative(token.last_used_at) : 'Never'}
          </p>
        </div>
        <div className="min-w-0">
          <p className="text-fg-muted/70">Limits</p>
          <p className="mt-1 flex items-center gap-1.5 text-fg">
            <span className="tabular font-mono">{token.profile.max_direct_tools}</span>
            <span className="text-fg-muted/60">direct</span>
            <span className="text-fg-muted/30">·</span>
            <span className="tabular font-mono">
              {token.profile.rate_limit_rpm != null ? `${token.profile.rate_limit_rpm} rpm` : '∞'}
            </span>
          </p>
        </div>
      </div>

      <div className="mt-auto flex flex-wrap items-center gap-1.5 border-t border-border bg-bg/25 px-4 py-3">
        {!isAdmin ? (
          <Button
            variant="secondary"
            size="sm"
            disabled={dead}
            onClick={onConnect}
            data-testid={`connect-config-${token.id}`}
          >
            <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            Copy Connect Config
          </Button>
        ) : null}
        <Button variant="secondary" size="sm" disabled={dead} onClick={onEdit} data-testid={`edit-profile-${token.id}`}>
          <SlidersHorizontal className="h-3.5 w-3.5" aria-hidden="true" />
          Edit Profile
        </Button>
        <Button variant="ghost" size="sm" disabled={dead} onClick={onRotate} data-testid={`rotate-token-${token.id}`}>
          <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />
          Rotate
        </Button>
        <Tooltip
          content={
            blockedRevoke
              ? 'Cannot revoke the last active admin token — you would lock yourself out of the Studio.'
              : null
          }
        >
          <span className="ml-auto">
            <Button
              variant="ghost"
              size="sm"
              disabled={dead || blockedRevoke}
              onClick={onRevoke}
              data-testid={`revoke-token-${token.id}`}
              className="text-status-error hover:bg-status-error/10 hover:text-status-error"
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              Revoke
            </Button>
          </span>
        </Tooltip>
      </div>
      <div className="flex items-center justify-between gap-3 border-t border-border px-4 py-2 font-mono text-[10px] text-fg-muted/55">
        <span className="truncate">{token.id}</span>
        <span className="shrink-0">created {formatShortDateTime(token.created_at)}</span>
      </div>
    </Card>
  )
}

type KeyAction = 'issue' | 'rotate' | 'revoke'

export default function KeysPage() {
  const { tokens, tokensError, servers, refreshTokens } = usePrism()
  const keysPoll = usePolled<KeyRecord[]>(() => getWrappedKeys(), 0)
  const wrappedKeys = keysPoll.data ?? []

  const [tab, setTab] = useState<'client' | 'admin'>('client')
  const [showRevoked, setShowRevoked] = useState(false)

  const [createOpen, setCreateOpen] = useState(false)
  const [createKind, setCreateKind] = useState<'client' | 'admin'>('client')
  const [profileId, setProfileId] = useState<string | null>(null)
  const [connectId, setConnectId] = useState<string | null>(null)
  const [rotateTarget, setRotateTarget] = useState<TokenInfo | null>(null)
  const [graceSeconds, setGraceSeconds] = useState(300)
  const [rotating, setRotating] = useState(false)
  const [revokeTarget, setRevokeTarget] = useState<TokenInfo | null>(null)
  const [secret, setSecret] = useState<TokenSecret | null>(null)

  const [keyAction, setKeyAction] = useState<KeyAction>('issue')
  const [issueClientId, setIssueClientId] = useState('')
  const [issueTtl, setIssueTtl] = useState('3600')
  const [rotateClientId, setRotateClientId] = useState('')
  const [rotateOldToken, setRotateOldToken] = useState('')
  const [rotateTtl, setRotateTtl] = useState('3600')
  const [revokeMode, setRevokeMode] = useState<'token' | 'client'>('token')
  const [revokeValue, setRevokeValue] = useState('')
  const [keyBusy, setKeyBusy] = useState(false)

  const clientTokens = tokens.filter((token) => token.kind === 'client')
  const adminTokens = tokens.filter((token) => token.kind === 'admin')
  const activeAdmins = adminTokens.filter((token) => !token.revoked).length
  const activeClients = clientTokens.filter((token) => !token.revoked).length

  const displayTokens = (list: TokenInfo[]): TokenInfo[] => {
    const filtered = list.filter((token) => showRevoked || !token.revoked)
    return [...filtered].sort((a, b) => {
      if (a.revoked !== b.revoked) return a.revoked ? 1 : -1
      return a.label.localeCompare(b.label)
    })
  }
  const displayedClients = displayTokens(clientTokens)
  const displayedAdmins = displayTokens(adminTokens)

  const profileToken = profileId ? tokens.find((token) => token.id === profileId) ?? null : null
  const connectToken = connectId ? tokens.find((token) => token.id === connectId) ?? null : null

  const openCreate = (kind: 'client' | 'admin') => {
    setCreateKind(kind)
    setCreateOpen(true)
  }

  const handleCreated = (issued: { token: string; label: string }, kind: 'client' | 'admin') => {
    refreshTokens()
    setSecret({
      title: kind === 'admin' ? 'Admin token created' : 'Client token created',
      token: issued.token,
      label: issued.label,
      note:
        kind === 'admin'
          ? 'Use this token on the sign-in screen of any Studio session. It can manage every credential.'
          : 'Use Copy Connect Config on the token card to get client-ready snippets with this credential wired in.',
    })
    toast.success('Token created', { description: issued.label })
  }

  const openRotate = (token: TokenInfo) => {
    setGraceSeconds(300)
    setRotateTarget(token)
  }

  const handleRotate = async () => {
    if (!rotateTarget || rotating) return
    const target = rotateTarget
    setRotating(true)
    try {
      const issued = await rotateToken(target.id, graceSeconds)
      setSecret({
        title: graceSeconds > 0 ? 'Token rotated · grace active' : 'Token rotated',
        token: issued.token,
        label: issued.label,
        note:
          graceSeconds > 0
            ? `The previous credential stays valid for ${formatDurationSeconds(graceSeconds)} (grace period) and is then rejected. Update clients with the new snippet before the timer expires.`
            : 'The previous credential was revoked immediately. Update every client with the new token now.',
      })
      setRotateTarget(null)
      toast.success('Token rotated', { description: issued.label })
      refreshTokens()
    } catch (err) {
      toast.error('Rotate failed', { description: errorMessage(err) })
    } finally {
      setRotating(false)
    }
  }

  const openRevoke = (token: TokenInfo) => {
    if (token.kind === 'admin' && !token.revoked && activeAdmins <= 1) {
      toast.error('Cannot revoke the last active admin token', {
        description: 'Create another admin token first so you do not lock yourself out.',
      })
      return
    }
    setRevokeTarget(token)
  }

  const handleIssueKey = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (keyBusy) return
    const clientId = issueClientId.trim()
    if (!clientId) {
      toast.error('client_id is required')
      return
    }
    const ttl = Number(issueTtl)
    if (!Number.isFinite(ttl) || ttl < 60) {
      toast.error('TTL must be at least 60 seconds')
      return
    }
    setKeyBusy(true)
    try {
      const result = await issueWrappedKey(clientId, Math.round(ttl))
      setSecret({
        title: 'Wrapped key issued',
        token: result.token,
        label: clientId,
        note: 'The wrapped key is shown once. The ledger keeps only unexpired key metadata (client_id, issued_at, expires_at).',
      })
      setIssueClientId('')
      keysPoll.refresh()
    } catch (err) {
      toast.error('Issue failed', { description: errorMessage(err) })
    } finally {
      setKeyBusy(false)
    }
  }

  const handleRotateKey = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (keyBusy) return
    const clientId = rotateClientId.trim()
    const oldToken = rotateOldToken.trim()
    if (!clientId || !oldToken) {
      toast.error('client_id and the previous wrapped token are both required')
      return
    }
    const ttl = Number(rotateTtl)
    if (!Number.isFinite(ttl) || ttl < 60) {
      toast.error('TTL must be at least 60 seconds')
      return
    }
    setKeyBusy(true)
    try {
      const result = await rotateWrappedKey({
        client_id: clientId,
        old_token: oldToken,
        ttl_seconds: Math.round(ttl),
      })
      setSecret({
        title: 'Wrapped key rotated',
        token: result.token,
        label: clientId,
        note: result.revoked_signature
          ? `The previous key signature (${result.revoked_signature.slice(0, 12)}…) was added to the revocation ledger.`
          : 'The previous wrapped key was revoked and the new key is shown once.',
      })
      setRotateOldToken('')
      keysPoll.refresh()
    } catch (err) {
      toast.error('Rotate failed', { description: errorMessage(err) })
    } finally {
      setKeyBusy(false)
    }
  }

  const handleRevokeKey = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (keyBusy) return
    const value = revokeValue.trim()
    if (!value) {
      toast.error(revokeMode === 'token' ? 'Paste the wrapped token to revoke' : 'Enter a client_id to revoke')
      return
    }
    setKeyBusy(true)
    try {
      await revokeWrappedKey(revokeMode === 'token' ? { token: value } : { client_id: value })
      toast.success(revokeMode === 'token' ? 'Wrapped key revoked' : `Revoked all keys for ${value}`)
      setRevokeValue('')
      keysPoll.refresh()
    } catch (err) {
      toast.error('Revoke failed', { description: errorMessage(err) })
    } finally {
      setKeyBusy(false)
    }
  }

  const rotateMeta = rotateTarget ? exposureMeta(rotateTarget.profile.exposure_mode) : null

  return (
    <div data-testid="page-keys" className="flex flex-col gap-5">
      <PageHeader
        eyebrow="Workspace"
        title="Access &amp; Keys"
        description="One credential per agent. Shape the exposure profile server-side, hand out connect snippets, and rotate with a zero-401 grace window."
        actions={
          <>
            <label className="flex cursor-pointer items-center gap-2 text-xs text-fg-muted" htmlFor="show-revoked">
              <Switch id="show-revoked" checked={showRevoked} onCheckedChange={setShowRevoked} data-testid="show-revoked" />
              Show revoked
            </label>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                refreshTokens()
                keysPoll.refresh()
              }}
            >
              <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
              Refresh
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => openCreate(tab === 'admin' ? 'admin' : 'client')}
              data-testid="new-token"
            >
              <Plus className="h-3.5 w-3.5" aria-hidden="true" />
              New token
            </Button>
          </>
        }
      />

      {tokensError && tokens.length === 0 ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-status-error/30 bg-status-error/10 px-4 py-3 text-xs text-status-error"
        >
          <span className="flex items-center gap-2">
            <CircleAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            Could not load tokens: {tokensError}
          </span>
          <Button variant="secondary" size="sm" onClick={refreshTokens}>
            Retry
          </Button>
        </div>
      ) : null}

      <Tabs
        value={tab}
        onValueChange={(value) => setTab(value === 'admin' ? 'admin' : 'client')}
        defaultValue="client"
      >
        <div className="flex flex-wrap items-center justify-between gap-3">
          <TabsList aria-label="Credential groups">
            <TabsTrigger value="client" data-testid="tab-client">
              Client tokens
              <span className="tabular font-mono text-[10px] text-fg-muted/70">
                {clientTokens.length}
              </span>
            </TabsTrigger>
            <TabsTrigger value="admin" data-testid="tab-admin">
              Admin &amp; wrapped keys
              <span className="tabular font-mono text-[10px] text-fg-muted/70">
                {adminTokens.length}
              </span>
            </TabsTrigger>
          </TabsList>
          <p className="text-[11px] text-fg-muted">
            <span className="tabular font-mono text-fg">{activeClients}</span> active client ·{' '}
            <span className="tabular font-mono text-fg">{activeAdmins}</span> active admin
          </p>
        </div>

        <TabsContent value="client" data-testid="client-panel">
          {clientTokens.length === 0 && !tokensError ? (
            tokens.length === 0 ? (
              <div className="space-y-2" data-testid="keys-loading">
                {Array.from({ length: 2 }).map((_, index) => (
                  <Skeleton key={index} className="h-44 w-full rounded-xl" />
                ))}
              </div>
            ) : (
              <EmptyState
                icon={<KeyRound className="h-4 w-4" aria-hidden="true" />}
                title="No client tokens yet"
                description="Create a client token to give an agent one URL and one key. Smart mode keeps the tool surface to 4 meta-tools plus anything you pin."
                className="py-12"
                action={
                  <Button variant="primary" size="sm" onClick={() => openCreate('client')}>
                    <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                    Create client token
                  </Button>
                }
              />
            )
          ) : displayedClients.length === 0 ? (
            <EmptyState
              icon={<KeyRound className="h-4 w-4" aria-hidden="true" />}
              title="All client tokens are revoked"
              description="Revoked credentials are hidden by default. Flip Show revoked to inspect them, or create a fresh token."
              className="py-12"
              action={
                <div className="flex items-center gap-2">
                  <Button variant="secondary" size="sm" onClick={() => setShowRevoked(true)}>
                    Show revoked
                  </Button>
                  <Button variant="primary" size="sm" onClick={() => openCreate('client')}>
                    <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                    New client token
                  </Button>
                </div>
              }
            />
          ) : (
            <div className="grid gap-3 xl:grid-cols-2">
              {displayedClients.map((token) => (
                <TokenCard
                  key={token.id}
                  token={token}
                  serversCount={servers.length}
                  isLastAdmin={false}
                  onConnect={() => setConnectId(token.id)}
                  onEdit={() => setProfileId(token.id)}
                  onRotate={() => openRotate(token)}
                  onRevoke={() => openRevoke(token)}
                />
              ))}
            </div>
          )}
        </TabsContent>

        <TabsContent value="admin" data-testid="admin-panel" className="space-y-5">
          <section>
            <div className="mb-2.5 flex items-center justify-between gap-3">
              <div>
                <h2 className="text-[13px] font-semibold tracking-tight text-fg">Admin tokens</h2>
                <p className="mt-0.5 text-xs text-fg-muted">
                  Console sign-in credentials. The last active admin token cannot be revoked.
                </p>
              </div>
              <Button variant="secondary" size="sm" onClick={() => openCreate('admin')} data-testid="new-admin-token">
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                New admin token
              </Button>
            </div>
            {displayedAdmins.length === 0 ? (
              <EmptyState
                icon={<KeyRound className="h-4 w-4" aria-hidden="true" />}
                title={showRevoked ? 'No admin tokens found' : 'No active admin tokens visible'}
                description="Admin tokens authenticate this Studio. Create one to sign in from another browser."
                action={
                  <Button variant="secondary" size="sm" onClick={() => openCreate('admin')}>
                    New admin token
                  </Button>
                }
              />
            ) : (
              <div className="grid gap-3 xl:grid-cols-2">
                {displayedAdmins.map((token) => (
                  <TokenCard
                    key={token.id}
                    token={token}
                    serversCount={servers.length}
                    isLastAdmin={token.kind === 'admin' && !token.revoked && activeAdmins <= 1}
                    onConnect={() => setConnectId(token.id)}
                    onEdit={() => setProfileId(token.id)}
                    onRotate={() => openRotate(token)}
                    onRevoke={() => openRevoke(token)}
                  />
                ))}
              </div>
            )}
          </section>

          <Card data-testid="wrapped-keys-card">
            <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border px-5 py-3.5">
              <div>
                <h2 className="flex items-center gap-2 text-[13px] font-semibold tracking-tight text-fg">
                  <KeySquare className="h-3.5 w-3.5 text-fg-muted" aria-hidden="true" />
                  Wrapped keys
                </h2>
                <p className="mt-0.5 text-xs leading-relaxed text-fg-muted">
                  Short-lived HMAC-wrapped keys from the legacy key ledger
                  (<code className="font-mono">/api/v1/admin/keys</code>). Only unexpired, unrevoked
                  entries are listed; signatures and plaintext never leave the server.
                </p>
              </div>
              <Button variant="secondary" size="sm" onClick={keysPoll.refresh}>
                <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                Refresh list
              </Button>
            </div>

            <div className="border-b border-border px-5 py-3.5">
              {keysPoll.error && wrappedKeys.length === 0 ? (
                <div
                  role="alert"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs text-status-error"
                >
                  <span>Could not read wrapped keys: {keysPoll.error}</span>
                  <Button variant="secondary" size="sm" onClick={keysPoll.refresh}>
                    Retry
                  </Button>
                </div>
              ) : keysPoll.loading && keysPoll.data === null ? (
                <div className="space-y-2">
                  {Array.from({ length: 3 }).map((_, index) => (
                    <Skeleton key={index} className="h-7 w-full" />
                  ))}
                </div>
              ) : wrappedKeys.length === 0 ? (
                <p className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-xs text-fg-muted">
                  No active wrapped keys in the ledger.
                </p>
              ) : (
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[480px] text-left">
                    <thead>
                      <tr className="border-b border-border">
                        <th className="px-1 py-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                          client_id
                        </th>
                        <th className="px-1 py-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                          Issued
                        </th>
                        <th className="px-1 py-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.12em] text-fg-muted/70">
                          Expires
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {wrappedKeys.map((key) => (
                        <tr key={`${key.client_id}-${key.issued_at}`} className="border-b border-border/60 last:border-b-0">
                          <td className="px-1 py-2 font-mono text-xs text-fg">{key.client_id}</td>
                          <td className="tabular px-1 py-2 font-mono text-[11px] text-fg-muted">
                            {formatDateTime(key.issued_at)}
                          </td>
                          <td className="tabular px-1 py-2 font-mono text-[11px] text-fg-muted">
                            {formatDateTime(key.expires_at)}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>

            <div className="px-5 py-4">
              <div className="mb-3 inline-flex h-8 items-center rounded-lg border border-border bg-bg/40 p-0.5">
                {(['issue', 'rotate', 'revoke'] as KeyAction[]).map((action) => (
                  <button
                    key={action}
                    type="button"
                    onClick={() => setKeyAction(action)}
                    className={cn(
                      'inline-flex h-7 items-center rounded-md px-2.5 text-xs font-medium capitalize transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                      keyAction === action
                        ? 'bg-elevated text-fg shadow-[inset_0_0_0_1px_var(--border)]'
                        : 'text-fg-muted hover:text-fg',
                    )}
                  >
                    {action}
                  </button>
                ))}
              </div>

              {keyAction === 'issue' ? (
                <form onSubmit={handleIssueKey} className="flex flex-wrap items-end gap-3" noValidate>
                  <Field label="client_id" htmlFor="issue-client-id" className="min-w-[200px] flex-1">
                    <Input
                      id="issue-client-id"
                      value={issueClientId}
                      onChange={(event) => setIssueClientId(event.target.value)}
                      placeholder="e.g. agent-cursor"
                      autoComplete="off"
                    />
                  </Field>
                  <Field label="TTL (seconds)" htmlFor="issue-ttl" className="w-[140px]">
                    <Input
                      id="issue-ttl"
                      type="number"
                      min={60}
                      step={1}
                      value={issueTtl}
                      onChange={(event) => setIssueTtl(event.target.value)}
                      className="tabular font-mono text-xs"
                    />
                  </Field>
                  <Button type="submit" variant="primary" size="md" loading={keyBusy}>
                    Issue key
                  </Button>
                </form>
              ) : keyAction === 'rotate' ? (
                <form onSubmit={handleRotateKey} className="flex flex-col gap-3" noValidate>
                  <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_140px]">
                    <Field label="client_id" htmlFor="rotate-client-id">
                      <Input
                        id="rotate-client-id"
                        value={rotateClientId}
                        onChange={(event) => setRotateClientId(event.target.value)}
                        placeholder="Same client_id as the old key"
                        autoComplete="off"
                      />
                    </Field>
                    <Field label="TTL (seconds)" htmlFor="rotate-ttl">
                      <Input
                        id="rotate-ttl"
                        type="number"
                        min={60}
                        step={1}
                        value={rotateTtl}
                        onChange={(event) => setRotateTtl(event.target.value)}
                        className="tabular font-mono text-xs"
                      />
                    </Field>
                  </div>
                  <Field
                    label="Previous wrapped token"
                    htmlFor="rotate-old-token"
                    hint="Rotate = issue a new key + revoke the old signature in one step."
                  >
                    <Input
                      id="rotate-old-token"
                      value={rotateOldToken}
                      onChange={(event) => setRotateOldToken(event.target.value)}
                      placeholder="Paste the previous wrapped token"
                      autoComplete="off"
                      spellCheck={false}
                      className="font-mono text-xs"
                    />
                  </Field>
                  <div>
                    <Button type="submit" variant="primary" size="md" loading={keyBusy}>
                      Rotate key
                    </Button>
                  </div>
                </form>
              ) : (
                <form onSubmit={handleRevokeKey} className="flex flex-wrap items-end gap-3" noValidate>
                  <Field label="Revoke by" htmlFor="revoke-mode" className="w-[150px]">
                    <Select
                      id="revoke-mode"
                      value={revokeMode}
                      onChange={(event) =>
                        setRevokeMode(event.target.value === 'client' ? 'client' : 'token')
                      }
                    >
                      <option value="token">By token</option>
                      <option value="client">By client_id</option>
                    </Select>
                  </Field>
                  <Field
                    label={revokeMode === 'token' ? 'Wrapped token' : 'client_id'}
                    htmlFor="revoke-value"
                    className="min-w-[220px] flex-1"
                    hint={revokeMode === 'client' ? 'Revokes every live key for that client_id.' : undefined}
                  >
                    <Input
                      id="revoke-value"
                      value={revokeValue}
                      onChange={(event) => setRevokeValue(event.target.value)}
                      placeholder={revokeMode === 'token' ? 'Paste wrapped token' : 'e.g. agent-cursor'}
                      autoComplete="off"
                      spellCheck={false}
                      className="font-mono text-xs"
                    />
                  </Field>
                  <Button type="submit" variant="danger" size="md" loading={keyBusy}>
                    <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                    Revoke key
                  </Button>
                </form>
              )}
              <p className="mt-3 text-[11px] leading-relaxed text-fg-muted/80">
                Plaintext keys are returned exactly once on issue or rotate. The ledger is in-memory
                and resets on gateway restart, matching the revocation table.
              </p>
            </div>
          </Card>
        </TabsContent>
      </Tabs>

      <TokenCreateDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        defaultKind={createKind}
        servers={servers}
        onCreated={handleCreated}
      />

      <TokenProfileSheet
        open={Boolean(profileToken)}
        onOpenChange={(open) => {
          if (!open) setProfileId(null)
        }}
        token={profileToken}
        servers={servers}
        onSaved={refreshTokens}
      />

      <ConnectDialog
        open={Boolean(connectToken)}
        onOpenChange={(open) => {
          if (!open) setConnectId(null)
        }}
        token={connectToken}
      />

      <Modal
        open={Boolean(rotateTarget)}
        onOpenChange={(next) => {
          if (!next && !rotating) setRotateTarget(null)
        }}
        title={rotateTarget ? `Rotate · ${rotateTarget.label}` : 'Rotate token'}
        description="Issue a fresh credential and keep the old one valid only for the grace window."
        className="max-w-md"
        testId="rotate-dialog"
        footer={
          <>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setRotateTarget(null)}
              disabled={rotating}
            >
              Cancel
            </Button>
            <Button
              variant="primary"
              size="sm"
              loading={rotating}
              onClick={() => {
                void handleRotate()
              }}
              data-testid="rotate-confirm"
            >
              <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />
              Rotate token
            </Button>
          </>
        }
      >
        {rotateTarget ? (
          <div className="space-y-3.5">
            <div className="rounded-lg border border-border bg-bg/40 px-3 py-2.5 text-xs">
              <div className="flex items-center justify-between gap-3">
                <span className="text-fg-muted">Credential</span>
                <span className="font-mono text-[11px] text-fg">{rotateTarget.token_masked}</span>
              </div>
              <div className="mt-2 flex items-center justify-between gap-3">
                <span className="text-fg-muted">Mode</span>
                {rotateMeta ? (
                  <Badge tone={rotateMeta.tone}>{rotateMeta.badge}</Badge>
                ) : null}
              </div>
            </div>
            <Field
              label="Grace period"
              htmlFor="rotate-grace"
              hint="The old credential keeps working until the window expires, then fails closed. Pick Immediate for a hard cutover."
            >
              <Select
                id="rotate-grace"
                data-testid="rotate-grace"
                value={String(graceSeconds)}
                onChange={(event) => setGraceSeconds(Number(event.target.value))}
              >
                {GRACE_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </Select>
            </Field>
            {graceSeconds > 0 ? (
              <div className="rounded-lg border border-status-degraded/30 bg-status-degraded/10 px-3 py-2 text-xs leading-relaxed text-status-degraded">
                The old credential stays valid for {formatDurationSeconds(graceSeconds)} after
                rotation. Update every client with the new snippet before the timer runs out.
              </div>
            ) : (
              <div className="rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error">
                The old credential stops working immediately. Every client still using it will get
                401 until you update it.
              </div>
            )}
          </div>
        ) : null}
      </Modal>

      <ConfirmDialog
        open={Boolean(revokeTarget)}
        onOpenChange={(open) => {
          if (!open) setRevokeTarget(null)
        }}
        title={revokeTarget ? `Revoke ${revokeTarget.label}?` : 'Revoke token'}
        description="Clients using this credential receive 401 on their next request. This cannot be undone."
        confirmLabel="Revoke token"
        tone="danger"
        onConfirm={async () => {
          if (!revokeTarget) return false
          const target = revokeTarget
          try {
            await revokeToken(target.id)
            toast.success('Token revoked', { description: target.label })
            setRevokeTarget(null)
            refreshTokens()
            return true
          } catch (err) {
            toast.error('Revoke failed', { description: errorMessage(err) })
            return false
          }
        }}
      >
        <div className="rounded-lg border border-status-error/25 bg-status-error/[0.06] px-3 py-2.5 text-xs leading-relaxed text-fg-muted">
          Token <code className="font-mono text-fg">{revokeTarget?.id}</code> ·{' '}
          <span className="font-mono">{revokeTarget?.token_masked}</span>
          {revokeTarget?.kind === 'admin'
            ? ' — this is an admin sign-in credential. Active sessions using it are signed out.'
            : ''}
        </div>
      </ConfirmDialog>

      <TokenSecretDialog secret={secret} onClose={() => setSecret(null)} />
    </div>
  )
}
