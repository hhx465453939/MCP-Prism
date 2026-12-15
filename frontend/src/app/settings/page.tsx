'use client'

import { useEffect, useMemo, useRef, useState } from 'react'
import {
  AlertTriangle,
  Check,
  CircleAlert,
  CloudDownload,
  Download,
  FileJson,
  Flame,
  Globe,
  KeyRound,
  Loader2,
  Network,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldAlert,
  Terminal,
  Upload,
} from 'lucide-react'
import { toast } from 'sonner'
import {
  applyUpdate,
  checkUpdate,
  confirmNetwork,
  getConfigSnapshot,
  getDoctor,
  getEnvStatus,
  getNetwork,
  getStack,
  putNetwork,
  reloadConfig,
  rollbackUpdate,
} from '@/lib/admin'
import { downloadTextFile } from '@/lib/api'
import {
  MIRROR_PRESETS,
  NETWORK_PRESETS,
  STACK_CLI_HINTS,
  STACK_IMPORT_HINT,
} from '@/lib/constants'
import { formatRelative, formatVersion } from '@/lib/format'
import { usePolled } from '@/lib/hooks'
import type {
  ConfigSnapshot,
  DoctorReport,
  EnvKeyStatus,
  NetInterface,
  NetworkPayload,
  StackPayload,
  UpdateStatus,
} from '@/lib/types'
import { cn, errorMessage } from '@/lib/utils'
import { usePrism } from '@/components/prism-provider'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle, CardTitleIcon } from '@/components/ui/card'
import { CodeBlock } from '@/components/ui/code-block'
import { ConfirmDialog } from '@/components/ui/confirm-dialog'
import { EmptyState, Skeleton } from '@/components/ui/empty-state'
import { Input, Select, Textarea } from '@/components/ui/input'
import { PageHeader } from '@/components/ui/page-header'
import { StatusDot, type StatusTone } from '@/components/ui/status-dot'
import { Switch } from '@/components/ui/switch'

function toneForCheck(status: string): StatusTone {
  if (status === 'ok') return 'healthy'
  if (status === 'error') return 'error'
  return 'degraded'
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function importPreview(raw: string): { ok: boolean; lines: string[] } {
  const trimmed = raw.trim()
  if (!trimmed) return { ok: false, lines: ['Paste a prism-stack-config.json export to preview.'] }
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch (error) {
    return { ok: false, lines: [`Invalid JSON: ${errorMessage(error)}`] }
  }
  if (!isRecord(parsed)) return { ok: false, lines: ['Expected a JSON object (config snapshot).'] }
  const providers = Array.isArray(parsed.providers) ? parsed.providers.length : null
  const hasShape =
    'port' in parsed ||
    'host' in parsed ||
    'providers' in parsed ||
    'admin_port' in parsed ||
    'require_client_key' in parsed
  if (!hasShape) {
    return {
      ok: false,
      lines: ['Unrecognized bundle: expected host / port / providers fields from GET /api/v1/admin/config.'],
    }
  }
  const lines: string[] = []
  if (typeof parsed.host === 'string') lines.push(`host: ${parsed.host}`)
  if (typeof parsed.port === 'number') lines.push(`mcp port: ${parsed.port}`)
  if (typeof parsed.admin_port === 'number') lines.push(`admin port: ${parsed.admin_port}`)
  if (typeof parsed.routing_mode === 'string') lines.push(`routing mode: ${parsed.routing_mode}`)
  if (providers !== null) lines.push(`providers listed: ${providers}`)
  lines.push(`fields: ${Object.keys(parsed).join(', ') || '—'}`)
  return { ok: true, lines }
}

function EnvBadge({ configured }: { configured: boolean }) {
  return (
    <Badge tone={configured ? 'accent' : 'neutral'} className="gap-1">
      <StatusDot tone={configured ? 'healthy' : 'neutral'} />
      {configured ? 'configured' : 'missing'}
    </Badge>
  )
}

export default function SettingsPage() {
  const {
    overview,
    interfaces,
    updateStatus,
    setUpdateStatus,
    refreshAll,
    refreshUpdateStatus,
  } = usePrism()

  const networkPoll = usePolled<NetworkPayload>(() => getNetwork(), 0)
  const doctorPoll = usePolled<DoctorReport>(() => getDoctor(), 0)
  const envPoll = usePolled<EnvKeyStatus[]>(() => getEnvStatus(), 0)
  const stackPoll = usePolled<StackPayload>(() => getStack(), 0)

  const network = networkPoll.data
  const doctor = doctorPoll.data
  const envKeys = useMemo(() => envPoll.data ?? [], [envPoll.data])
  const stack = stackPoll.data

  // ----- Update card -------------------------------------------------------
  const [mirror, setMirror] = useState('')
  const [customMirror, setCustomMirror] = useState(false)
  const [checking, setChecking] = useState(false)
  const [applying, setApplying] = useState(false)
  const [rollingBack, setRollingBack] = useState(false)
  const [confirmApply, setConfirmApply] = useState(false)
  const [confirmRollback, setConfirmRollback] = useState(false)
  const [restartNotice, setRestartNotice] = useState<string | null>(null)

  const handleCheckUpdate = async () => {
    if (checking) return
    setChecking(true)
    try {
      const status: UpdateStatus = await checkUpdate()
      setUpdateStatus(status)
      if (status.last_error) {
        toast.error('Update check failed', { description: status.last_error })
      } else if (status.update_available) {
        toast.success(`Update available: ${formatVersion(status.latest_version)}`, {
          description: status.release_notes ?? undefined,
        })
      } else {
        toast.success('You are on the latest release', {
          description: `Current version ${formatVersion(status.current_version)}`,
        })
      }
    } catch (error) {
      toast.error('Update check failed', { description: errorMessage(error) })
    } finally {
      setChecking(false)
    }
  }

  const handleApply = async (): Promise<boolean | void> => {
    setApplying(true)
    try {
      const result = await applyUpdate(mirror.trim() || undefined)
      if (result.ok) {
        toast.success('Update applied', {
          description: result.message ?? `${result.from ?? ''} → ${result.to ?? ''}`,
        })
        if (result.restarting) {
          setRestartNotice(
            'The gateway is restarting now. The console will reconnect automatically; refresh if it stays offline for more than a minute.',
          )
        }
        refreshUpdateStatus()
        refreshAll()
        return true
      }
      toast.error('Update was not applied', { description: result.message ?? 'Unknown response' })
      return false
    } catch (error) {
      toast.error('Update failed', { description: errorMessage(error) })
      return false
    } finally {
      setApplying(false)
    }
  }

  const handleRollback = async (): Promise<boolean | void> => {
    setRollingBack(true)
    try {
      const result = await rollbackUpdate()
      if (result.ok) {
        toast.success('Rolled back to the previous binary', {
          description: result.message ?? undefined,
        })
        refreshUpdateStatus()
        refreshAll()
        return true
      }
      toast.error('Rollback failed', { description: result.message ?? 'Unknown response' })
      return false
    } catch (error) {
      toast.error('Rollback failed', { description: errorMessage(error) })
      return false
    } finally {
      setRollingBack(false)
    }
  }

  // ----- Network card ------------------------------------------------------
  const ifaceList: NetInterface[] = useMemo(() => {
    const fromNetwork = network?.interfaces ?? []
    return fromNetwork.length > 0 ? fromNetwork : interfaces
  }, [interfaces, network])

  const [preset, setPreset] = useState('custom')
  const [bindAddresses, setBindAddresses] = useState<string[]>([])
  const [allowlistEnabled, setAllowlistEnabled] = useState(false)
  const [cidrsText, setCidrsText] = useState('')
  const [savingNetwork, setSavingNetwork] = useState(false)
  const [confirmingNetwork, setConfirmingNetwork] = useState(false)
  const [networkDirty, setNetworkDirty] = useState(false)

  useEffect(() => {
    if (!network) return
    setPreset(network.config.preset || 'custom')
    setBindAddresses(network.config.bind_addresses ?? [])
    setAllowlistEnabled(network.config.ip_allowlist_enabled ?? false)
    setCidrsText((network.config.allowed_cidrs ?? []).join('\n'))
    setNetworkDirty(false)
  }, [network])

  const candidateAddresses = useMemo(() => {
    const seen = new Set<string>(['127.0.0.1'])
    for (const item of ifaceList) {
      if (item.ip) seen.add(item.ip)
    }
    for (const address of bindAddresses) {
      if (address) seen.add(address)
    }
    return [...seen]
  }, [bindAddresses, ifaceList])

  const toggleAddress = (address: string) => {
    setNetworkDirty(true)
    setPreset('custom')
    setBindAddresses((previous) =>
      previous.includes(address) ? previous.filter((item) => item !== address) : [...previous, address],
    )
  }

  const handleSaveNetwork = async () => {
    if (savingNetwork) return
    const cidrs = cidrsText
      .split(/[\n,]+/)
      .map((item) => item.trim())
      .filter(Boolean)
    if (allowlistEnabled && cidrs.length === 0) {
      toast.error('Allowlist is enabled but has no CIDRs', {
        description: 'Add at least one source CIDR or turn the source allowlist off.',
      })
      return
    }
    if (preset === 'custom' && bindAddresses.length === 0) {
      toast.error('Select at least one bind address')
      return
    }
    setSavingNetwork(true)
    try {
      await putNetwork({
        preset,
        ...(preset === 'custom'
          ? { bind_addresses: bindAddresses, admin_bind_addresses: bindAddresses }
          : {}),
        ip_allowlist_enabled: allowlistEnabled,
        allowed_cidrs: cidrs,
        force_drop_localhost: false,
      })
      toast.success('Exposure applied — confirm within 30 seconds', {
        description: 'Unconfirmed changes automatically roll back to the previous listeners.',
      })
      networkPoll.refresh()
      refreshAll()
    } catch (error) {
      toast.error('Applying exposure failed', { description: errorMessage(error) })
    } finally {
      setSavingNetwork(false)
    }
  }

  const handleConfirmNetwork = async () => {
    if (confirmingNetwork) return
    setConfirmingNetwork(true)
    try {
      await confirmNetwork()
      toast.success('Exposure confirmed — auto-rollback cancelled')
      networkPoll.refresh()
      doctorPoll.refresh()
    } catch (error) {
      toast.error('Confirm failed', { description: errorMessage(error) })
    } finally {
      setConfirmingNetwork(false)
    }
  }

  const doctorHintText = useMemo(() => {
    const hints = doctor?.firewall.hints ?? []
    if (hints.length > 0) return hints.join('\n')
    return [
      '# Allow private LAN / mesh subnets only — never 0.0.0.0/0 on public WAN',
      'sudo ufw allow from <private-subnet> to any port <mcp-port> proto tcp',
      'sudo ufw allow from <private-subnet> to any port <admin-port> proto tcp',
    ].join('\n')
  }, [doctor])

  // ----- Credentials & stack ----------------------------------------------
  const [envFilter, setEnvFilter] = useState('')
  const [reloading, setReloading] = useState(false)
  const [exporting, setExporting] = useState(false)
  const [importText, setImportText] = useState('')
  const [importResult, setImportResult] = useState<{ ok: boolean; lines: string[] } | null>(null)
  const importFileRef = useRef<HTMLInputElement | null>(null)

  const filteredEnv = useMemo(() => {
    const needle = envFilter.trim().toLowerCase()
    const sorted = [...envKeys].sort((left, right) => {
      if (left.configured !== right.configured) return left.configured ? -1 : 1
      return left.key.localeCompare(right.key)
    })
    if (!needle) return sorted
    return sorted.filter((item) => item.key.toLowerCase().includes(needle))
  }, [envFilter, envKeys])

  const configuredCount = envKeys.filter((item) => item.configured).length

  const handleReloadConfig = async () => {
    if (reloading) return
    setReloading(true)
    try {
      const result = await reloadConfig()
      if (result.error) {
        toast.error('Hot reload finished with an error', { description: result.error })
      } else {
        toast.success('Configuration reloaded', {
          description: 'Providers were reconciled incrementally — untouched servers kept running.',
        })
      }
      envPoll.refresh()
      doctorPoll.refresh()
      networkPoll.refresh()
      refreshAll()
    } catch (error) {
      toast.error('Config reload failed', { description: errorMessage(error) })
    } finally {
      setReloading(false)
    }
  }

  const handleExportStack = async () => {
    if (exporting) return
    setExporting(true)
    try {
      const snapshot: ConfigSnapshot = await getConfigSnapshot()
      downloadTextFile(
        'prism-stack-config.json',
        JSON.stringify(snapshot, null, 2),
        'application/json',
      )
      toast.success('Redacted stack snapshot exported', {
        description: 'Secrets are never present in /api/v1/admin/config.',
      })
    } catch (error) {
      toast.error('Export failed', { description: errorMessage(error) })
    } finally {
      setExporting(false)
    }
  }

  const handleImportFile = async (file: File | null) => {
    if (!file) return
    try {
      const text = await file.text()
      setImportText(text)
      setImportResult(importPreview(text))
    } catch (error) {
      setImportResult({ ok: false, lines: [`Could not read file: ${errorMessage(error)}`] })
    }
  }

  const handlePreviewImport = () => {
    setImportResult(importPreview(importText))
  }

  // ----- Render ------------------------------------------------------------
  const updateBusy = checking || applying || rollingBack
  const updateCardStatus: StatusTone = updateStatus?.last_error
    ? 'error'
    : updateStatus?.update_available
      ? 'degraded'
      : updateStatus
        ? 'healthy'
        : 'neutral'

  const doctorTone: StatusTone = !doctor ? 'neutral' : doctor.ok ? 'healthy' : 'error'
  const pending = network?.pending ?? null

  return (
    <div data-testid="page-settings" className="flex flex-col gap-5">
      <PageHeader
        eyebrow="Operations"
        title="Settings & Updates"
        description="Software updates, network exposure with firewall guidance, credential status and portable stack bundles — all from the single binary."
        actions={
          <Button
            variant="secondary"
            size="sm"
            data-testid="settings-refresh-all"
            onClick={() => {
              networkPoll.refresh()
              doctorPoll.refresh()
              envPoll.refresh()
              stackPoll.refresh()
              refreshAll()
            }}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
            Refresh
          </Button>
        }
      />

      {restartNotice ? (
        <div
          role="status"
          data-testid="update-restart-notice"
          className="flex items-start gap-2 rounded-xl border border-status-degraded/30 bg-status-degraded/10 px-4 py-3 text-xs leading-relaxed text-status-degraded"
        >
          <Loader2 className="mt-0.5 h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden="true" />
          <span>{restartNotice}</span>
        </div>
      ) : null}

      {/* ---------------------------------------------------------------- */}
      {/* Software Update                                                   */}
      {/* ---------------------------------------------------------------- */}
      <Card data-testid="settings-update-card">
        <CardHeader>
          <div className="flex items-start gap-3">
            <CardTitleIcon>
              <CloudDownload className="h-4 w-4" aria-hidden="true" />
            </CardTitleIcon>
            <div>
              <CardTitle className="flex flex-wrap items-center gap-2">
                Software Update
                <Badge tone={updateCardStatus === 'error' ? 'error' : updateCardStatus === 'degraded' ? 'degraded' : 'accent'} className="gap-1">
                  <StatusDot tone={updateCardStatus} pulse={updateStatus?.update_available} />
                  {updateStatus?.update_available ? 'update available' : updateStatus?.last_error ? 'check failed' : 'up to date'}
                </Badge>
              </CardTitle>
              <CardDescription>
                GitHub Releases of <code className="font-mono">hhx465453939/MCP-Prism</code> with mirror fallback,
                mandatory SHA-256 verification, atomic swap and <code className="font-mono">.prev</code> rollback.
                The passive checker runs every 6h and never auto-restarts unless <code className="font-mono">MCP_PRISM_AUTO_UPDATE=true</code>.
              </CardDescription>
            </div>
          </div>
          <Badge tone="outline" className="shrink-0">
            auto-update {updateStatus?.auto_update ? 'on' : 'off'}
          </Badge>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <div className="rounded-lg border border-border bg-bg/50 p-3">
              <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">Current</p>
              <p className="tabular mt-1 font-mono text-[15px] font-semibold text-fg">
                {updateStatus ? formatVersion(updateStatus.current_version) : '—'}
              </p>
            </div>
            <div className="rounded-lg border border-border bg-bg/50 p-3">
              <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">Latest release</p>
              <p className="tabular mt-1 font-mono text-[15px] font-semibold text-fg">
                {updateStatus?.latest_version ? formatVersion(updateStatus.latest_version) : '—'}
              </p>
            </div>
            <div className="rounded-lg border border-border bg-bg/50 p-3">
              <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">Last checked</p>
              <p className="mt-1 text-[12px] text-fg">
                {updateStatus?.checked_at ? formatRelative(updateStatus.checked_at) : 'never'}
              </p>
            </div>
            <div className="rounded-lg border border-border bg-bg/50 p-3">
              <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">Rollback backup</p>
              <p className="mt-1 text-[12px] text-fg">
                {updateStatus?.can_rollback ? 'available (.prev)' : 'not present'}
              </p>
            </div>
          </div>

          {updateStatus?.last_error ? (
            <div
              role="alert"
              data-testid="update-error"
              className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error"
            >
              <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{updateStatus.last_error}</span>
            </div>
          ) : null}

          {updateStatus?.release_notes ? (
            <div className="rounded-lg border border-border bg-bg/40 p-3">
              <p className="mb-1.5 font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
                Release notes{updateStatus.latest_version ? ` · ${formatVersion(updateStatus.latest_version)}` : ''}
              </p>
              <pre className="max-h-40 overflow-auto whitespace-pre-wrap font-sans text-xs leading-relaxed text-fg/90">
                {updateStatus.release_notes}
              </pre>
              {updateStatus.release_url ? (
                <a
                  href={updateStatus.release_url}
                  target="_blank"
                  rel="noreferrer"
                  className="mt-2 inline-flex text-[11px] font-medium text-accent hover:underline"
                >
                  View release on GitHub
                </a>
              ) : null}
            </div>
          ) : null}

          <div className="flex flex-col gap-2 rounded-lg border border-border bg-bg/40 p-3">
            <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
              GitHub mirror preference (optional)
            </p>
            <div className="flex flex-wrap items-center gap-2">
              <Select
                aria-label="Mirror preset"
                data-testid="update-mirror-select"
                value={customMirror ? '__custom' : mirror}
                onChange={(event) => {
                  const value = event.target.value
                  if (value === '__custom') {
                    setCustomMirror(true)
                  } else {
                    setCustomMirror(false)
                    setMirror(value)
                  }
                }}
                className="h-8 w-auto min-w-44 text-xs"
              >
                <option value="">Direct GitHub (no mirror)</option>
                {MIRROR_PRESETS.map((item) => (
                  <option key={item} value={item}>
                    {item}
                  </option>
                ))}
                <option value="__custom">Custom mirror…</option>
              </Select>
              {customMirror ? (
                <Input
                  value={mirror}
                  onChange={(event) => setMirror(event.target.value)}
                  placeholder="https://mirror.example.com"
                  className="h-8 max-w-xs font-mono text-xs"
                  aria-label="Custom mirror URL"
                />
              ) : null}
              <span className="text-[11px] text-fg-muted">
                Server also honors <code className="font-mono">MCP_PRISM_GH_MIRRORS</code> /{' '}
                <code className="font-mono">GH_MIRRORS</code>.
              </span>
            </div>
          </div>

          {overview?.version ? (
            <p className="text-[11px] text-fg-muted">
              Running gateway reports version{' '}
              <span className="font-mono text-fg">{formatVersion(overview.version)}</span>; binary{' '}
              <span className="break-all font-mono text-fg">{updateStatus?.binary_path || '—'}</span>
            </p>
          ) : null}
        </CardContent>
        <CardFooter>
          <Button
            variant="secondary"
            size="sm"
            data-testid="update-check"
            loading={checking}
            disabled={updateBusy}
            onClick={() => {
              void handleCheckUpdate()
            }}
          >
            {!checking ? <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" /> : null}
            Check now
          </Button>
          <Button
            variant="secondary"
            size="sm"
            data-testid="update-rollback"
            disabled={updateBusy || !updateStatus?.can_rollback}
            onClick={() => setConfirmRollback(true)}
          >
            <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
            Rollback
          </Button>
          <Button
            variant="primary"
            size="sm"
            data-testid="update-apply"
            loading={applying}
            disabled={updateBusy || !updateStatus?.update_available}
            onClick={() => setConfirmApply(true)}
          >
            {!applying ? <Download className="h-3.5 w-3.5" aria-hidden="true" /> : null}
            Update & restart
          </Button>
        </CardFooter>
      </Card>

      <ConfirmDialog
        open={confirmApply}
        onOpenChange={setConfirmApply}
        title="Update & restart the gateway?"
        description={
          <span>
            The new binary is downloaded, verified against <code className="font-mono">SHA256SUMS</code> and swapped
            atomically while the current binary is kept as <code className="font-mono">.prev</code>. After a successful
            swap the service restarts and in-flight MCP connections reconnect.
          </span>
        }
        confirmLabel="Download & apply"
        onConfirm={handleApply}
      />
      <ConfirmDialog
        open={confirmRollback}
        onOpenChange={setConfirmRollback}
        title="Roll back to the previous binary?"
        description="The current binary is replaced by the preserved .prev backup and the service is asked to restart."
        confirmLabel="Rollback"
        tone="danger"
        onConfirm={handleRollback}
      />

      {/* ---------------------------------------------------------------- */}
      {/* Network & Reachability                                            */}
      {/* ---------------------------------------------------------------- */}
      <Card data-testid="settings-network-card">
        <CardHeader>
          <div className="flex items-start gap-3">
            <CardTitleIcon>
              <Network className="h-4 w-4" aria-hidden="true" />
            </CardTitleIcon>
            <div>
              <CardTitle className="flex flex-wrap items-center gap-2">
                Network &amp; Reachability
                <Badge tone={doctorTone === 'error' ? 'error' : 'neutral'} className="gap-1">
                  <StatusDot tone={doctorTone} />
                  {doctor ? (doctor.ok ? 'doctor ok' : 'doctor attention') : 'not checked'}
                </Badge>
              </CardTitle>
              <CardDescription>
                Exposure is persisted in <code className="font-mono">config/prism/network.json</code> and rebound live.
                A change not confirmed within 30 seconds rolls back automatically, so a wrong bind never locks you out.
              </CardDescription>
            </div>
          </div>
          <Button
            variant="ghost"
            size="sm"
            data-testid="doctor-refresh"
            onClick={() => doctorPoll.refresh()}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
            Re-run doctor
          </Button>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          {pending ? (
            <div
              role="status"
              data-testid="network-pending-banner"
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-status-degraded/40 bg-status-degraded/10 px-3 py-2.5 text-xs text-status-degraded"
            >
              <span className="flex items-start gap-2">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                <span>
                  Exposure change is pending confirmation. It will auto-roll back to{' '}
                  <strong className="font-semibold">{pending.rollback_preset}</strong> unless you confirm now.
                </span>
              </span>
              <Button
                variant="primary"
                size="sm"
                data-testid="network-confirm"
                loading={confirmingNetwork}
                onClick={() => {
                  void handleConfirmNetwork()
                }}
              >
                <Check className="h-3.5 w-3.5" aria-hidden="true" />
                Confirm exposure
              </Button>
            </div>
          ) : null}

          <div className="grid gap-4 lg:grid-cols-2">
            {/* Bind configuration */}
            <div className="flex flex-col gap-3 rounded-lg border border-border bg-bg/40 p-3">
              <p className="font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
                Bind addresses
              </p>
              <div className="flex flex-wrap gap-1.5">
                {(network?.effective_bind ?? []).map((address) => (
                  <Badge key={`mcp-${address}`} tone="outline" className="font-mono">
                    mcp {address}:{overview?.port ?? 8787}
                  </Badge>
                ))}
                {(network?.effective_admin_bind ?? []).map((address) => (
                  <Badge key={`admin-${address}`} tone="outline" className="font-mono">
                    panel {address}:{overview?.admin_port ?? 10950}
                  </Badge>
                ))}
              </div>

              <div className="grid gap-2 sm:grid-cols-2">
                <div className="flex flex-col gap-1.5">
                  <label htmlFor="network-preset" className="text-xs font-medium text-fg-muted">
                    Exposure preset
                  </label>
                  <Select
                    id="network-preset"
                    data-testid="network-preset"
                    value={preset}
                    onChange={(event) => {
                      setPreset(event.target.value)
                      setNetworkDirty(true)
                    }}
                    className="h-8 text-xs"
                  >
                    {NETWORK_PRESETS.map((item) => (
                      <option key={item.value} value={item.value}>
                        {item.label}
                      </option>
                    ))}
                    <option value="custom">Custom (pick addresses)</option>
                  </Select>
                  <p className="text-[11px] leading-snug text-fg-muted/85">
                    {NETWORK_PRESETS.find((item) => item.value === preset)?.hint ??
                      'Pick the exact bind addresses below.'}
                  </p>
                </div>
                <div className="flex flex-col gap-1.5">
                  <label htmlFor="network-allowlist" className="text-xs font-medium text-fg-muted">
                    Source IP allowlist
                  </label>
                  <div className="flex items-center gap-2">
                    <Switch
                      id="network-allowlist"
                      data-testid="network-allowlist"
                      checked={allowlistEnabled}
                      onCheckedChange={(checked) => {
                        setAllowlistEnabled(checked)
                        setNetworkDirty(true)
                      }}
                    />
                    <span className="text-xs text-fg">
                      {allowlistEnabled ? 'Enabled (loopback always allowed)' : 'Disabled — any reachable source'}
                    </span>
                  </div>
                  <p className="text-[11px] leading-snug text-fg-muted/85">
                    127.0.0.1 / ::1 stay reachable even when the list is wrong (anti-lockout).
                  </p>
                </div>
              </div>

              {preset === 'custom' ? (
                <div className="flex flex-col gap-1.5">
                  <span className="text-xs font-medium text-fg-muted">Bind addresses</span>
                  <div className="grid gap-1.5 sm:grid-cols-2">
                    {candidateAddresses.map((address) => {
                      const iface = ifaceList.find((item) => item.ip === address)
                      const checked = bindAddresses.includes(address)
                      return (
                        <label
                          key={address}
                          className={cn(
                            'flex cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-[11px] transition-colors',
                            checked
                              ? 'border-accent/40 bg-accent/10 text-fg'
                              : 'border-border bg-surface/60 text-fg-muted hover:border-border-strong',
                          )}
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => toggleAddress(address)}
                            className="h-3.5 w-3.5 accent-[var(--accent)]"
                          />
                          <span className="font-mono text-fg">{address}</span>
                          <span className="ml-auto truncate text-[10px] text-fg-muted/80">
                            {iface ? `${iface.kind} · ${iface.name}` : 'loopback'}
                          </span>
                        </label>
                      )
                    })}
                  </div>
                </div>
              ) : null}

              <div className="flex flex-col gap-1.5">
                <label htmlFor="network-cidrs" className="text-xs font-medium text-fg-muted">
                  Allowed source CIDRs (one per line or comma separated)
                </label>
                <Textarea
                  id="network-cidrs"
                  data-testid="network-cidrs"
                  value={cidrsText}
                  onChange={(event) => {
                    setCidrsText(event.target.value)
                    setNetworkDirty(true)
                  }}
                  placeholder={'<private-subnet>/24\n<mesh-subnet>/16'}
                  disabled={!allowlistEnabled}
                  className="min-h-16 text-[11.5px]"
                />
                <p className="text-[11px] leading-snug text-fg-muted/85">
                  Narrower is safer. Loopback is always permitted regardless of this list.
                </p>
              </div>

              <div className="flex items-center gap-2">
                <Button
                  variant="primary"
                  size="sm"
                  data-testid="network-save"
                  loading={savingNetwork}
                  disabled={!network || savingNetwork || !networkDirty}
                  onClick={() => {
                    void handleSaveNetwork()
                  }}
                >
                  {!savingNetwork ? <Save className="h-3.5 w-3.5" aria-hidden="true" /> : null}
                  Apply exposure
                </Button>
                <span className="text-[11px] text-fg-muted">
                  {networkDirty ? 'Unsaved changes' : 'Matches persisted network.json'}
                </span>
              </div>
            </div>

            {/* Doctor + firewall */}
            <div className="flex flex-col gap-3 rounded-lg border border-border bg-bg/40 p-3">
              <div className="flex items-center justify-between gap-2">
                <p className="flex items-center gap-1.5 font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
                  <ShieldAlert className="h-3 w-3" aria-hidden="true" />
                  Doctor &amp; firewall guidance
                </p>
                {doctor ? (
                  <Badge tone={doctor.ok ? 'accent' : 'error'} className="gap-1">
                    <StatusDot tone={doctorTone} />
                    {doctor.ok ? 'all checks passed' : 'blocking errors'}
                  </Badge>
                ) : null}
              </div>

              {doctorPoll.error ? (
                <div className="rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs text-status-error">
                  {doctorPoll.error}
                </div>
              ) : null}

              {!doctor ? (
                doctorPoll.loading ? (
                  <div className="flex flex-col gap-2">
                    <Skeleton className="h-6 w-full" />
                    <Skeleton className="h-6 w-5/6" />
                    <Skeleton className="h-6 w-2/3" />
                  </div>
                ) : (
                  <EmptyState title="No doctor report yet" description="Press Re-run doctor to probe listeners and providers." />
                )
              ) : (
                <>
                  <ul className="flex flex-col gap-1.5">
                    {doctor.checks.map((check) => (
                      <li
                        key={check.id ?? check.title ?? check.detail}
                        className="flex items-start gap-2 rounded-md border border-border/70 bg-surface/50 px-2.5 py-1.5"
                      >
                        <StatusDot tone={toneForCheck(check.status)} className="mt-1" />
                        <div className="min-w-0">
                          <p className="text-[11.5px] font-medium text-fg">{check.title ?? check.id ?? 'check'}</p>
                          <p className="break-words text-[11px] leading-snug text-fg-muted">{check.detail}</p>
                        </div>
                        <Badge
                          tone={check.status === 'ok' ? 'accent' : check.status === 'error' ? 'error' : 'degraded'}
                          className="ml-auto shrink-0"
                        >
                          {check.status}
                        </Badge>
                      </li>
                    ))}
                  </ul>

                  <div
                    className={cn(
                      'flex items-start gap-2 rounded-lg border px-3 py-2 text-[11px] leading-relaxed',
                      doctor.firewall.detected && doctor.firewall.active
                        ? 'border-status-degraded/30 bg-status-degraded/10 text-status-degraded'
                        : 'border-border bg-surface/50 text-fg-muted',
                    )}
                  >
                    <Flame className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                    <span>
                      {doctor.firewall.detected
                        ? `Host firewall detected (${doctor.firewall.active ? 'active' : 'inactive'}).`
                        : 'No host firewall detected via doctor.'}{' '}
                      {doctor.firewall.hints.length > 0
                        ? 'The panel port is blocked from private clients unless the rules below are applied (doctor never modifies the firewall).'
                        : 'Only expose private LAN / mesh subnets; never open ports to 0.0.0.0/0 on a public WAN.'}
                    </span>
                  </div>

                  {doctor.firewall.hints.length > 0 ? (
                    <CodeBlock
                      code={doctorHintText}
                      filename="run on the gateway host · private subnets only"
                      copyTestId="doctor-copy-hints"
                      maxHeightClass="max-h-36"
                    />
                  ) : (
                    <div className="rounded-md border border-border/70 bg-surface/50 px-2.5 py-2 text-[11px] leading-relaxed text-fg-muted">
                      No firewall rules are required right now (loopback-only bind), or no host firewall was detected.
                      Keep the panel on a private network and prefer an SSH tunnel or reverse proxy for remote access.
                    </div>
                  )}
                  <div className="flex flex-wrap gap-1.5 text-[11px] text-fg-muted">
                    <Badge tone="outline" className="font-mono">
                      listeners: {doctor.listeners.filter((item) => item.listening).length}/{doctor.listeners.length}
                    </Badge>
                    <Badge tone="outline" className="font-mono">
                      providers: {doctor.providers.available}/{doctor.providers.total}
                    </Badge>
                    <Badge tone="outline" className="font-mono">
                      stdio online: {doctor.providers.stdio_online}/{doctor.providers.stdio_total}
                    </Badge>
                  </div>
                </>
              )}
            </div>
          </div>
        </CardContent>
      </Card>

      {/* ---------------------------------------------------------------- */}
      {/* Credentials & Stack                                               */}
      {/* ---------------------------------------------------------------- */}
      <div className="grid gap-5 xl:grid-cols-2">
        <Card data-testid="settings-env-card">
          <CardHeader>
            <div className="flex items-start gap-3">
              <CardTitleIcon>
                <KeyRound className="h-4 w-4" aria-hidden="true" />
              </CardTitleIcon>
              <div>
                <CardTitle className="flex flex-wrap items-center gap-2">
                  Credential Vault Status
                  <Badge tone="outline">
                    {configuredCount}/{envKeys.length} configured
                  </Badge>
                </CardTitle>
                <CardDescription>
                  Only <code className="font-mono">set/unset</code> plus a last-4 mask is ever returned — full values
                  stay in <code className="font-mono">.env</code> and never cross the API boundary.
                </CardDescription>
              </div>
            </div>
            <Button
              variant="ghost"
              size="sm"
              data-testid="env-refresh"
              onClick={() => envPoll.refresh()}
            >
              <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
              Refresh
            </Button>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <Input
              value={envFilter}
              onChange={(event) => setEnvFilter(event.target.value)}
              placeholder="Filter keys… (e.g. BRAVE, MCP_PRISM_UPDATE)"
              aria-label="Filter credential keys"
              data-testid="env-filter"
              className="h-8 text-xs"
            />
            {envPoll.loading && envKeys.length === 0 ? (
              <div className="flex flex-col gap-2">
                <Skeleton className="h-7 w-full" />
                <Skeleton className="h-7 w-4/5" />
                <Skeleton className="h-7 w-3/5" />
              </div>
            ) : filteredEnv.length === 0 ? (
              <EmptyState
                title="No matching keys"
                description="Clear the filter or check that the gateway can read the host .env file."
              />
            ) : (
              <div className="max-h-80 overflow-auto rounded-lg border border-border">
                <table className="w-full border-collapse text-left text-[11.5px]">
                  <thead className="sticky top-0 bg-surface/95 backdrop-blur">
                    <tr className="border-b border-border text-[10px] uppercase tracking-[0.12em] text-fg-muted/70">
                      <th className="px-3 py-2 font-medium">Key</th>
                      <th className="px-3 py-2 font-medium">State</th>
                      <th className="px-3 py-2 font-medium">Masked preview</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filteredEnv.map((item) => (
                      <tr key={item.key} className="border-b border-border/60 last:border-b-0">
                        <td className="px-3 py-1.5 font-mono text-fg">{item.key}</td>
                        <td className="px-3 py-1.5">
                          <EnvBadge configured={item.configured} />
                        </td>
                        <td className="px-3 py-1.5 font-mono text-fg-muted">
                          {item.configured ? item.masked_preview ?? '…****' : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <p className="text-[11px] leading-relaxed text-fg-muted/85">
              Provider keys live in the host <code className="font-mono">.env</code>; update them there, then use hot
              reload instead of restarting the service.
            </p>
          </CardContent>
          <CardFooter>
            <Button
              variant="secondary"
              size="sm"
              data-testid="config-reload"
              loading={reloading}
              onClick={() => {
                void handleReloadConfig()
              }}
            >
              {!reloading ? <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" /> : null}
              Hot reload config
            </Button>
          </CardFooter>
        </Card>

        <Card data-testid="settings-stack-card">
          <CardHeader>
            <div className="flex items-start gap-3">
              <CardTitleIcon>
                <FileJson className="h-4 w-4" aria-hidden="true" />
              </CardTitleIcon>
              <div>
                <CardTitle className="flex flex-wrap items-center gap-2">
                  Stack Export &amp; Import
                  <Badge tone="outline">{stack?.entries.length ?? 0} stdio entries</Badge>
                </CardTitle>
                <CardDescription>
                  Export a redacted configuration bundle from the Admin API for backup or migration. Imports are
                  preview-only in the console — apply bundles on the host with the CLI.
                </CardDescription>
              </div>
            </div>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <div className="flex flex-wrap gap-2">
              <Button
                variant="secondary"
                size="sm"
                data-testid="stack-export"
                loading={exporting}
                onClick={() => {
                  void handleExportStack()
                }}
              >
                {!exporting ? <Download className="h-3.5 w-3.5" aria-hidden="true" /> : null}
                Export redacted JSON
              </Button>
              <Button
                variant="ghost"
                size="sm"
                data-testid="stack-refresh"
                onClick={() => stackPoll.refresh()}
              >
                <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                Refresh stack
              </Button>
            </div>

            {stack && stack.entries.length > 0 ? (
              <div className="max-h-40 overflow-auto rounded-lg border border-border">
                <table className="w-full border-collapse text-left text-[11.5px]">
                  <thead className="sticky top-0 bg-surface/95 backdrop-blur">
                    <tr className="border-b border-border text-[10px] uppercase tracking-[0.12em] text-fg-muted/70">
                      <th className="px-3 py-2 font-medium">ID</th>
                      <th className="px-3 py-2 font-medium">Deploy</th>
                      <th className="px-3 py-2 font-medium">Enabled</th>
                      <th className="px-3 py-2 font-medium">Secrets</th>
                    </tr>
                  </thead>
                  <tbody>
                    {stack.entries.map((entry, index) => (
                      <tr
                        key={`${String(entry.id ?? 'entry')}-${index}`}
                        className="border-b border-border/60 last:border-b-0"
                      >
                        <td className="px-3 py-1.5 font-mono text-fg">{String(entry.id ?? '—')}</td>
                        <td className="px-3 py-1.5 text-fg-muted">{String(entry.deploy_kind ?? entry.kind ?? '—')}</td>
                        <td className="px-3 py-1.5">
                          <Badge tone={entry.enabled === false ? 'neutral' : 'accent'}>
                            {entry.enabled === false ? 'disabled' : 'enabled'}
                          </Badge>
                        </td>
                        <td className="px-3 py-1.5 text-fg-muted">
                          {entry.has_secret_env ? 'key env present' : '—'}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <div className="rounded-lg border border-border/70 bg-bg/40 px-3 py-2 text-[11px] text-fg-muted">
                {stackPoll.loading ? 'Loading stdio stack…' : 'No stdio providers registered in this stack.'}
              </div>
            )}

            <div className="flex flex-col gap-1.5 rounded-lg border border-border bg-bg/40 p-3">
              <p className="flex items-center gap-1.5 font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
                <Upload className="h-3 w-3" aria-hidden="true" />
                Import preview
              </p>
              <input
                ref={importFileRef}
                type="file"
                accept="application/json,.json"
                className="hidden"
                data-testid="stack-import-file"
                onChange={(event) => {
                  void handleImportFile(event.target.files?.[0] ?? null)
                  event.target.value = ''
                }}
              />
              <Textarea
                value={importText}
                onChange={(event) => {
                  setImportText(event.target.value)
                  setImportResult(null)
                }}
                placeholder='Paste an exported prism-stack-config.json here…'
                aria-label="Stack bundle JSON"
                data-testid="stack-import-textarea"
                className="min-h-20 text-[11px]"
              />
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="stack-import-preview"
                  onClick={handlePreviewImport}
                >
                  <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                  Validate preview
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => importFileRef.current?.click()}
                >
                  Choose file…
                </Button>
                <Badge tone="degraded" className="ml-auto">
                  {STACK_IMPORT_HINT}
                </Badge>
              </div>
              {importResult ? (
                <div
                  data-testid="stack-import-result"
                  className={cn(
                    'rounded-md border px-2.5 py-2 text-[11px] leading-relaxed',
                    importResult.ok
                      ? 'border-accent/30 bg-accent/10 text-fg'
                      : 'border-status-error/30 bg-status-error/10 text-status-error',
                  )}
                >
                  <p className="font-medium">
                    {importResult.ok
                      ? 'Valid bundle — preview only, nothing was written'
                      : 'Bundle validation failed'}
                  </p>
                  <ul className="mt-1 list-inside list-disc font-mono text-[10.5px] text-fg-muted">
                    {importResult.lines.map((line) => (
                      <li key={line}>{line}</li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </div>

            <div className="flex flex-col gap-1.5">
              <p className="flex items-center gap-1.5 font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/70">
                <Terminal className="h-3 w-3" aria-hidden="true" />
                CLI commands for real backup / restore
              </p>
              {STACK_CLI_HINTS.map((hint) => (
                <CodeBlock
                  key={hint.label}
                  code={hint.command}
                  filename={hint.label}
                  copyTestId={`stack-cli-${hint.label.toLowerCase().replace(/\s+/g, '-')}`}
                  maxHeightClass="max-h-16"
                />
              ))}
            </div>
          </CardContent>
        </Card>
      </div>

      <div className="flex items-center gap-2 rounded-xl border border-border bg-surface/60 px-4 py-3 text-[11px] leading-relaxed text-fg-muted">
        <Globe className="h-3.5 w-3.5 shrink-0 text-fg-muted/80" aria-hidden="true" />
        <span>
          Reachable endpoints:{' '}
          <code className="font-mono text-fg">/mcp</code> (single endpoint for smart / scoped / full tokens),{' '}
          <code className="font-mono text-fg">/mcp/{'{provider_id}'}</code> (legacy scoped compatibility) and this panel
          on port <span className="font-mono text-fg">{overview?.admin_port ?? 10950}</span>. For remote access prefer
          an SSH tunnel or reverse proxy over exposing panel ports to the public internet.
        </span>
      </div>
    </div>
  )
}
