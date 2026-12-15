'use client'

import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Check, CircleAlert, Plus, Save, SlidersHorizontal } from 'lucide-react'
import { toast } from 'sonner'
import { createToken, updateToken } from '@/lib/admin'
import { EXPOSURE_OPTIONS } from '@/lib/constants'
import type { IssuedToken, ServerInfo, TokenInfo } from '@/lib/types'
import { cn, errorMessage, splitList } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Modal } from '@/components/ui/dialog'
import { Field, Input, Select, Textarea } from '@/components/ui/input'
import { Sheet } from '@/components/ui/sheet'
import { StatusDot } from '@/components/ui/status-dot'
import { Switch } from '@/components/ui/switch'

function ExposureModePicker({
  value,
  onChange,
}: {
  value: string
  onChange: (mode: 'smart' | 'scoped' | 'full') => void
}) {
  return (
    <div className="grid gap-2 sm:grid-cols-3" role="radiogroup" aria-label="Exposure mode">
      {EXPOSURE_OPTIONS.map((option) => {
        const active = value === option.value
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={active}
            data-testid={`exposure-${option.value}`}
            onClick={() => onChange(option.value)}
            className={cn(
              'flex flex-col rounded-lg border p-2.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
              active
                ? 'border-accent/50 bg-accent/[0.07] shadow-[inset_0_0_0_1px_color-mix(in_srgb,var(--accent)_25%,transparent)]'
                : 'border-border bg-bg/40 hover:border-border-strong hover:bg-elevated/50',
            )}
          >
            <span className="flex items-center justify-between gap-1">
              <span className="text-xs font-medium text-fg">{option.label}</span>
              {active ? (
                <Check className="h-3 w-3 text-accent" aria-hidden="true" />
              ) : (
                <span className="h-2 w-2 rounded-full border border-border-strong" aria-hidden="true" />
              )}
            </span>
            <span className="mt-1 text-[10.5px] leading-snug text-fg-muted">{option.description}</span>
          </button>
        )
      })}
    </div>
  )
}

function AllowedProvidersPicker({
  servers,
  restricted,
  onRestrictedChange,
  selected,
  onSelectedChange,
}: {
  servers: ServerInfo[]
  restricted: boolean
  onRestrictedChange: (value: boolean) => void
  selected: string[]
  onSelectedChange: (value: string[]) => void
}) {
  const toggle = (id: string) => {
    onSelectedChange(selected.includes(id) ? selected.filter((item) => item !== id) : [...selected, id])
  }
  const sorted = [...servers].sort((a, b) => (a.title || a.id).localeCompare(b.title || b.id))
  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-3 rounded-lg border border-border bg-bg/40 px-3 py-2">
        <div className="min-w-0">
          <p className="text-xs font-medium text-fg">Restrict to selected servers</p>
          <p className="mt-0.5 text-[11px] leading-snug text-fg-muted">
            Off = all servers (current and future) are in scope. On = only checked server ids are
            discoverable or callable.
          </p>
        </div>
        <Switch
          checked={restricted}
          onCheckedChange={onRestrictedChange}
          aria-label="Restrict to selected servers"
          data-testid="restrict-servers"
        />
      </div>
      {restricted ? (
        <div className="overflow-hidden rounded-lg border border-border bg-bg/30">
          <div className="flex items-center justify-between border-b border-border px-3 py-1.5">
            <span className="font-mono text-[10px] uppercase tracking-[0.12em] text-fg-muted/70">
              {selected.length} / {sorted.length} selected
            </span>
            <div className="flex items-center gap-1.5 text-[11px]">
              <button
                type="button"
                onClick={() => onSelectedChange(sorted.map((server) => server.id))}
                className="text-fg-muted transition-colors hover:text-fg"
              >
                Select all
              </button>
              <span className="text-fg-muted/30">·</span>
              <button
                type="button"
                onClick={() => onSelectedChange([])}
                className="text-fg-muted transition-colors hover:text-fg"
              >
                Clear
              </button>
            </div>
          </div>
          {sorted.length === 0 ? (
            <p className="px-3 py-3 text-[11px] text-fg-muted">
              No servers reported by the gateway yet. Turn this off to allow all servers instead.
            </p>
          ) : (
            <div className="grid max-h-44 gap-0.5 overflow-y-auto p-1.5 sm:grid-cols-2">
              {sorted.map((server) => {
                const checked = selected.includes(server.id)
                return (
                  <label
                    key={server.id}
                    className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 transition-colors hover:bg-elevated"
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() => toggle(server.id)}
                      className="h-3.5 w-3.5 shrink-0 accent-[var(--accent)]"
                    />
                    <StatusDot tone={server.online ? 'healthy' : 'neutral'} />
                    <span className="min-w-0 flex-1 truncate text-xs text-fg">
                      {server.title || server.id}
                    </span>
                    <span className="max-w-[110px] truncate font-mono text-[10px] text-fg-muted/70">
                      {server.id}
                    </span>
                  </label>
                )
              })}
            </div>
          )}
        </div>
      ) : null}
    </div>
  )
}

function parseProfileForm(
  values: {
    mode: string
    restricted: boolean
    allowed: string[]
    pinnedText: string
    maxDirect: string
    rpm: string
  },
  servers: ServerInfo[],
):
  | {
      ok: true
      payload: {
        exposure_mode: string
        allowed_providers: string[] | null
        pinned_tools: string[]
        max_direct_tools: number
        rate_limit_rpm: number | null
      }
    }
  | { ok: false; error: string } {
  if (values.restricted && values.allowed.length === 0) {
    return {
      ok: false,
      error: 'Select at least one server, or turn off the server restriction.',
    }
  }
  const known = new Set(servers.map((server) => server.id))
  const unknown = values.allowed.filter((id) => !known.has(id))
  if (values.restricted && unknown.length > 0) {
    return { ok: false, error: `Unknown server ids selected: ${unknown.join(', ')}` }
  }
  const maxDirectValue = Number(values.maxDirect)
  if (!Number.isInteger(maxDirectValue) || maxDirectValue < 0) {
    return { ok: false, error: 'Max direct tools must be a non-negative integer.' }
  }
  let rateLimit: number | null = null
  if (values.rpm.trim()) {
    const parsed = Number(values.rpm)
    if (!Number.isFinite(parsed) || parsed <= 0) {
      return {
        ok: false,
        error: 'Rate limit must be a positive requests-per-minute value, or empty for unlimited.',
      }
    }
    rateLimit = Math.round(parsed)
  }
  return {
    ok: true,
    payload: {
      exposure_mode: values.mode,
      allowed_providers: values.restricted ? values.allowed : null,
      pinned_tools: splitList(values.pinnedText),
      max_direct_tools: maxDirectValue,
      rate_limit_rpm: rateLimit,
    },
  }
}

export interface TokenCreateDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  defaultKind: 'client' | 'admin'
  servers: ServerInfo[]
  onCreated: (issued: IssuedToken, kind: 'client' | 'admin') => void
}

export function TokenCreateDialog({
  open,
  onOpenChange,
  defaultKind,
  servers,
  onCreated,
}: TokenCreateDialogProps) {
  const [label, setLabel] = useState('')
  const [kind, setKind] = useState<'client' | 'admin'>(defaultKind)
  const [mode, setMode] = useState('smart')
  const [restricted, setRestricted] = useState(false)
  const [allowed, setAllowed] = useState<string[]>([])
  const [pinnedText, setPinnedText] = useState('')
  const [maxDirect, setMaxDirect] = useState('16')
  const [rpm, setRpm] = useState('')
  const [creating, setCreating] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    setLabel('')
    setKind(defaultKind)
    setMode('smart')
    setRestricted(false)
    setAllowed([])
    setPinnedText('')
    setMaxDirect('16')
    setRpm('')
    setCreating(false)
    setError(null)
  }, [open, defaultKind])

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (creating) return
    const labelValue = label.trim()
    if (!labelValue) {
      setError('Give this token a label so you can recognise it later.')
      return
    }
    const parsed = parseProfileForm({ mode, restricted, allowed, pinnedText, maxDirect, rpm }, servers)
    if (!parsed.ok) {
      setError(parsed.error)
      return
    }
    setCreating(true)
    setError(null)
    try {
      const issued = await createToken({
        label: labelValue,
        kind,
        exposure_mode: parsed.payload.exposure_mode,
        allowed_providers: parsed.payload.allowed_providers,
        pinned_tools: parsed.payload.pinned_tools,
        max_direct_tools: parsed.payload.max_direct_tools,
        rate_limit_rpm: parsed.payload.rate_limit_rpm,
      })
      onCreated(issued, kind)
      onOpenChange(false)
    } catch (err) {
      const message = errorMessage(err)
      setError(message)
      toast.error('Could not create token', { description: message })
    } finally {
      setCreating(false)
    }
  }

  return (
    <Modal
      open={open}
      onOpenChange={(next) => {
        if (!creating) onOpenChange(next)
      }}
      title="Create token"
      description={
        kind === 'admin'
          ? 'Admin tokens sign in to this Studio and manage every credential.'
          : 'Client tokens authenticate MCP clients against /mcp using the server-side profile below.'
      }
      className="max-w-2xl"
      testId="token-create-dialog"
      footer={
        <>
          <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)} disabled={creating}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="sm"
            type="submit"
            form="token-create-form"
            loading={creating}
            data-testid="token-create-submit"
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            Create token
          </Button>
        </>
      }
    >
      <form id="token-create-form" onSubmit={handleSubmit} className="flex flex-col gap-4" noValidate>
        {error ? (
          <div
            role="alert"
            className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error"
          >
            <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_150px]">
          <Field label="Label" htmlFor="token-label" hint="Who or what uses this token, e.g. openclaw-laptop.">
            <Input
              id="token-label"
              data-testid="token-label"
              value={label}
              onChange={(event) => setLabel(event.target.value)}
              placeholder="e.g. openclaw-laptop"
              autoFocus
              autoComplete="off"
            />
          </Field>
          <Field label="Kind" htmlFor="token-kind" hint={kind === 'admin' ? 'Console sign-in' : 'Gateway access'}>
            <Select
              id="token-kind"
              data-testid="token-kind"
              value={kind}
              onChange={(event) => setKind(event.target.value === 'admin' ? 'admin' : 'client')}
            >
              <option value="client">client</option>
              <option value="admin">admin</option>
            </Select>
          </Field>
        </div>

        <div className="space-y-1.5">
          <p className="text-xs font-medium text-fg-muted">Exposure mode</p>
          <ExposureModePicker value={mode} onChange={(next) => setMode(next)} />
        </div>

        <div className="space-y-1.5">
          <p className="text-xs font-medium text-fg-muted">Server scope</p>
          <AllowedProvidersPicker
            servers={servers}
            restricted={restricted}
            onRestrictedChange={setRestricted}
            selected={allowed}
            onSelectedChange={setAllowed}
          />
        </div>

        <Field
          label="Pinned tools"
          htmlFor="token-pinned"
          hint="One tool name per line (or comma separated). In Smart mode these are exposed directly alongside the 4 meta-tools, e.g. pubmed__search."
        >
          <Textarea
            id="token-pinned"
            data-testid="token-pinned"
            value={pinnedText}
            onChange={(event) => setPinnedText(event.target.value)}
            rows={3}
            placeholder="pubmed__search"
            spellCheck={false}
          />
        </Field>

        <div className="grid gap-3 sm:grid-cols-2">
          <Field
            label="Max direct tools"
            htmlFor="token-max-direct"
            hint="Cap on tools exposed directly in Scoped or Full mode."
          >
            <Input
              id="token-max-direct"
              type="number"
              min={0}
              step={1}
              value={maxDirect}
              onChange={(event) => setMaxDirect(event.target.value)}
              className="tabular font-mono text-xs"
            />
          </Field>
          <Field
            label="Rate limit (RPM)"
            htmlFor="token-rpm"
            hint="Optional requests-per-minute ceiling. Leave empty for unlimited."
          >
            <Input
              id="token-rpm"
              type="number"
              min={1}
              step={1}
              value={rpm}
              onChange={(event) => setRpm(event.target.value)}
              placeholder="unlimited"
              className="tabular font-mono text-xs"
            />
          </Field>
        </div>
      </form>
    </Modal>
  )
}

export interface TokenProfileSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  token: TokenInfo | null
  servers: ServerInfo[]
  onSaved: () => Promise<void> | void
}

export function TokenProfileSheet({
  open,
  onOpenChange,
  token,
  servers,
  onSaved,
}: TokenProfileSheetProps) {
  const loadedRef = useRef<string | null>(null)
  const [mode, setMode] = useState('smart')
  const [restricted, setRestricted] = useState(false)
  const [allowed, setAllowed] = useState<string[]>([])
  const [pinnedText, setPinnedText] = useState('')
  const [maxDirect, setMaxDirect] = useState('16')
  const [rpm, setRpm] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open || !token) {
      if (!open) loadedRef.current = null
      return
    }
    if (loadedRef.current === token.id) return
    loadedRef.current = token.id
    const profile = token.profile
    setMode(profile.exposure_mode || 'full')
    setRestricted(profile.allowed_providers !== null)
    setAllowed(profile.allowed_providers ?? [])
    setPinnedText(profile.pinned_tools.join('\n'))
    setMaxDirect(String(profile.max_direct_tools ?? 16))
    setRpm(profile.rate_limit_rpm != null ? String(profile.rate_limit_rpm) : '')
    setSaving(false)
    setError(null)
  }, [open, token])

  const handleSave = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!token || saving) return
    const parsed = parseProfileForm({ mode, restricted, allowed, pinnedText, maxDirect, rpm }, servers)
    if (!parsed.ok) {
      setError(parsed.error)
      return
    }
    setSaving(true)
    setError(null)
    try {
      await updateToken(token.id, parsed.payload)
      toast.success('Profile updated', {
        description: `${token.label} · ${mode} · ${
          parsed.payload.allowed_providers === null
            ? 'all servers'
            : `${parsed.payload.allowed_providers.length} server${parsed.payload.allowed_providers.length === 1 ? '' : 's'}`
        }`,
      })
      await onSaved()
      loadedRef.current = null
      onOpenChange(false)
    } catch (err) {
      const message = errorMessage(err)
      setError(message)
      toast.error('Could not update profile', { description: message })
    } finally {
      setSaving(false)
    }
  }

  return (
    <Sheet
      open={open}
      onOpenChange={(next) => {
        if (!saving) onOpenChange(next)
      }}
      title={token ? `Edit profile · ${token.label}` : 'Edit profile'}
      description="Exposure mode, server scope, pinned tools and limits for this credential. Applies to new MCP requests immediately."
      widthClass="w-full max-w-[600px]"
      testId="token-profile-sheet"
      footer={
        <>
          <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)} disabled={saving}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="sm"
            type="submit"
            form="token-profile-form"
            loading={saving}
            data-testid="token-profile-save"
          >
            <Save className="h-3.5 w-3.5" aria-hidden="true" />
            Save profile
          </Button>
        </>
      }
    >
      {token ? (
        <form id="token-profile-form" onSubmit={handleSave} className="flex flex-col gap-4" noValidate>
          <div className="rounded-lg border border-border bg-bg/40 px-3 py-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <SlidersHorizontal className="h-3.5 w-3.5 text-fg-muted" aria-hidden="true" />
              <span className="text-xs font-medium text-fg">{token.label}</span>
              <Badge tone={token.kind === 'admin' ? 'neutral' : 'outline'} className="uppercase">
                {token.kind}
              </Badge>
              <span className="ml-auto font-mono text-[11px] text-fg-muted">{token.token_masked}</span>
            </div>
          </div>

          {error ? (
            <div
              role="alert"
              className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error"
            >
              <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{error}</span>
            </div>
          ) : null}

          <div className="space-y-1.5">
            <p className="text-xs font-medium text-fg-muted">Exposure mode</p>
            <ExposureModePicker value={mode} onChange={(next) => setMode(next)} />
          </div>

          <div className="space-y-1.5">
            <p className="text-xs font-medium text-fg-muted">Server scope</p>
            <AllowedProvidersPicker
              servers={servers}
              restricted={restricted}
              onRestrictedChange={setRestricted}
              selected={allowed}
              onSelectedChange={setAllowed}
            />
          </div>

          <Field
            label="Pinned tools"
            htmlFor="profile-pinned"
            hint="One tool name per line (or comma separated). Exposed directly in Smart mode alongside the 4 meta-tools."
          >
            <Textarea
              id="profile-pinned"
              value={pinnedText}
              onChange={(event) => setPinnedText(event.target.value)}
              rows={3}
              placeholder="pubmed__search"
              spellCheck={false}
            />
          </Field>

          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Max direct tools" htmlFor="profile-max-direct" hint="Used in Scoped / Full modes.">
              <Input
                id="profile-max-direct"
                type="number"
                min={0}
                step={1}
                value={maxDirect}
                onChange={(event) => setMaxDirect(event.target.value)}
                className="tabular font-mono text-xs"
              />
            </Field>
            <Field label="Rate limit (RPM)" htmlFor="profile-rpm" hint="Leave empty for unlimited.">
              <Input
                id="profile-rpm"
                type="number"
                min={1}
                step={1}
                value={rpm}
                onChange={(event) => setRpm(event.target.value)}
                placeholder="unlimited"
                className="tabular font-mono text-xs"
              />
            </Field>
          </div>
        </form>
      ) : null}
    </Sheet>
  )
}
