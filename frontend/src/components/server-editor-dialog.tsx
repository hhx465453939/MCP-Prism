'use client'

import { useEffect, useRef, useState, type FormEvent } from 'react'
import { CircleAlert, Plus, Save } from 'lucide-react'
import { toast } from 'sonner'
import { createRemoteServer, createStdioServer, updateServer } from '@/lib/admin'
import type { ServerInfo } from '@/lib/types'
import { errorMessage, formatKeyValueLines, parseKeyValueLines } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Modal } from '@/components/ui/dialog'
import { Field, Input, Select, Textarea } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'

export interface ServerEditorDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** null → create a new server; otherwise edit this one. */
  server: ServerInfo | null
  onSaved: () => void
}

type EditableKind = 'stdio' | 'remote'

export function ServerEditorDialog({ open, onOpenChange, server, onSaved }: ServerEditorDialogProps) {
  const loadedKeyRef = useRef<string | null>(null)
  const [kind, setKind] = useState<EditableKind>('stdio')
  const [serverId, setServerId] = useState('')
  const [title, setTitle] = useState('')
  const [category, setCategory] = useState('')
  const [command, setCommand] = useState('')
  const [argsText, setArgsText] = useState('')
  const [envText, setEnvText] = useState('')
  const [cwd, setCwd] = useState('')
  const [enabled, setEnabled] = useState(true)
  const [rpm, setRpm] = useState('30')
  const [url, setUrl] = useState('')
  const [headersText, setHeadersText] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const isEdit = server !== null
  const editingKind = server?.kind

  useEffect(() => {
    if (!open) {
      loadedKeyRef.current = null
      return
    }
    const key = server ? `${server.id}:${server.kind}` : 'new'
    if (loadedKeyRef.current === key) return
    loadedKeyRef.current = key
    setKind(server && server.kind === 'remote' ? 'remote' : 'stdio')
    setServerId(server?.id ?? '')
    setTitle(server?.title ?? '')
    setCategory(server?.category ?? '')
    setCommand(server?.command ?? '')
    setArgsText((server?.args ?? []).join('\n'))
    setEnvText(formatKeyValueLines(server?.env ?? null))
    setCwd(server?.cwd ?? '')
    setEnabled(server?.enabled ?? true)
    setRpm(String(server?.rpm ?? (server && server.kind === 'remote' ? 60 : 30)))
    setUrl(server?.url ?? '')
    setHeadersText(formatKeyValueLines(server?.headers ?? null))
    setSaving(false)
    setError(null)
  }, [open, server])

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (saving) return
    const id = serverId.trim()
    if (!isEdit && !id) {
      setError('Server id is required.')
      return
    }
    if (/\s/.test(id)) {
      setError('Server id cannot contain whitespace.')
      return
    }
    const rpmNumber = Number(rpm)
    if (!Number.isFinite(rpmNumber) || rpmNumber <= 0) {
      setError('RPM must be a positive number.')
      return
    }
    const args = argsText
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean)
    const env = parseKeyValueLines(envText)
    const headers = parseKeyValueLines(headersText)
    const resolvedTitle = title.trim() || id

    setSaving(true)
    setError(null)
    try {
      if (!isEdit) {
        if (kind === 'stdio') {
          if (!command.trim()) {
            setError('Command is required for a stdio server.')
            setSaving(false)
            return
          }
          await createStdioServer(id, command.trim(), {
            title: resolvedTitle,
            category: category.trim() || undefined,
            args,
            env,
            cwd: cwd.trim() || undefined,
            enabled,
            rpm: rpmNumber,
          })
          toast.success('Server added', { description: `${resolvedTitle} · ${kind}` })
        } else {
          if (!/^https?:\/\//i.test(url.trim())) {
            setError('Remote servers need an http:// or https:// endpoint URL.')
            setSaving(false)
            return
          }
          await createRemoteServer(id, {
            title: resolvedTitle,
            url: url.trim(),
            headers,
            rpm: rpmNumber,
          })
          toast.success('Remote server added', { description: resolvedTitle })
        }
      } else if (kind === 'stdio') {
        const result = await updateServer(id, {
          title: resolvedTitle,
          category: category.trim() || undefined,
          args,
          env,
          cwd: cwd.trim() || undefined,
          enabled,
          rpm: rpmNumber,
        })
        if (result.error) {
          toast.warning('Saved, but the hot reload reported an error', {
            description: String(result.error),
          })
        } else {
          toast.success('Server saved', { description: `${resolvedTitle} · reloaded` })
        }
      } else {
        const result = await updateServer(id, {
          title: resolvedTitle,
          url: url.trim(),
          headers,
          rpm: rpmNumber,
        })
        if (result.error) {
          toast.warning('Saved, but the hot reload reported an error', {
            description: String(result.error),
          })
        } else {
          toast.success('Server saved', { description: `${resolvedTitle} · reloaded` })
        }
      }
      onSaved()
      loadedKeyRef.current = null
      onOpenChange(false)
    } catch (err) {
      const message = errorMessage(err)
      setError(message)
      toast.error(isEdit ? 'Could not save server' : 'Could not add server', { description: message })
    } finally {
      setSaving(false)
    }
  }

  const readOnlyKind = isEdit && editingKind === 'builtin'

  return (
    <Modal
      open={open}
      onOpenChange={(next) => {
        if (!saving) onOpenChange(next)
      }}
      title={isEdit ? `Edit ${server?.title || server?.id || 'server'}` : 'Add MCP server'}
      description={
        readOnlyKind
          ? 'Builtin servers are compiled into the gateway and cannot be edited here.'
          : isEdit
            ? 'Changes are written to the provider config and hot-reloaded for this server only.'
            : 'Register a stdio process or a remote HTTP MCP endpoint. Other providers stay untouched.'
      }
      className="max-w-2xl"
      testId="server-editor"
      footer={
        <>
          <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)} disabled={saving}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="sm"
            type="submit"
            form="server-editor-form"
            loading={saving}
            disabled={readOnlyKind}
            data-testid="server-editor-save"
          >
            {isEdit ? <Save className="h-3.5 w-3.5" aria-hidden="true" /> : <Plus className="h-3.5 w-3.5" aria-hidden="true" />}
            {isEdit ? 'Save & reload' : 'Create server'}
          </Button>
        </>
      }
    >
      <form id="server-editor-form" onSubmit={handleSubmit} className="flex flex-col gap-4" noValidate>
        {error ? (
          <div
            role="alert"
            className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error"
          >
            <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Server id" htmlFor="server-id" hint={isEdit ? 'Ids are immutable.' : 'Used as the tool namespace: <id>__<tool>.'}>
            <Input
              id="server-id"
              value={serverId}
              onChange={(event) => setServerId(event.target.value)}
              placeholder="e.g. pubmed"
              disabled={isEdit}
              autoComplete="off"
              spellCheck={false}
              className="font-mono text-xs"
            />
          </Field>
          <Field label="Transport" hint={isEdit ? 'Kind is fixed after creation.' : undefined}>
            {isEdit ? (
              <div className="flex h-9 items-center gap-2 rounded-lg border border-border bg-bg/40 px-3">
                <Badge tone="neutral" className="font-mono">
                  {editingKind}
                </Badge>
                <span className="text-xs text-fg-muted">{kind === 'remote' ? 'HTTP / SSE endpoint' : 'stdio child process'}</span>
              </div>
            ) : (
              <Select
                value={kind}
                onChange={(event) => setKind(event.target.value === 'remote' ? 'remote' : 'stdio')}
                aria-label="Server transport"
              >
                <option value="stdio">stdio · child process</option>
                <option value="remote">remote · HTTP / SSE endpoint</option>
              </Select>
            )}
          </Field>
        </div>

        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Display title" htmlFor="server-title">
            <Input
              id="server-title"
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder="e.g. PubMed"
              disabled={readOnlyKind}
            />
          </Field>
          <Field label="Category" htmlFor="server-category" hint="Grouping label shown in listings.">
            <Input
              id="server-category"
              value={category}
              onChange={(event) => setCategory(event.target.value)}
              placeholder="e.g. research"
              disabled={readOnlyKind || kind === 'remote'}
            />
          </Field>
        </div>

        {kind === 'stdio' ? (
          <>
            <Field
              label="Command"
              htmlFor="server-command"
              hint={isEdit ? 'The launch command is immutable; delete and re-add to change it.' : 'Executable resolved on the gateway host PATH.'}
            >
              <Input
                id="server-command"
                value={command}
                onChange={(event) => setCommand(event.target.value)}
                placeholder="e.g. npx or /path/to/venv/bin/python"
                disabled={isEdit}
                autoComplete="off"
                spellCheck={false}
                className="font-mono text-xs"
              />
            </Field>
            <div className="grid gap-3 sm:grid-cols-2">
              <Field label="Arguments" htmlFor="server-args" hint="One argument per line (spaces inside a line are preserved).">
                <Textarea
                  id="server-args"
                  value={argsText}
                  onChange={(event) => setArgsText(event.target.value)}
                  rows={4}
                  placeholder={'-y\nmcp-server-pubmed'}
                  spellCheck={false}
                />
              </Field>
              <Field label="Working directory" htmlFor="server-cwd" hint="Optional. Leave empty to use the gateway runtime directory.">
                <Input
                  id="server-cwd"
                  value={cwd}
                  onChange={(event) => setCwd(event.target.value)}
                  placeholder="Optional cwd"
                  className="font-mono text-xs"
                  spellCheck={false}
                />
              </Field>
            </div>
            <Field
              label="Environment variables"
              htmlFor="server-env"
              hint="One KEY=VALUE per line. Secret values are masked when read back; replace a line to rotate a key."
            >
              <Textarea
                id="server-env"
                value={envText}
                onChange={(event) => setEnvText(event.target.value)}
                rows={5}
                placeholder="API_KEY=…"
                spellCheck={false}
              />
            </Field>
            <div className="flex flex-wrap items-center gap-6">
              <label className="flex cursor-pointer items-center gap-2 text-xs text-fg-muted">
                <Switch checked={enabled} onCheckedChange={setEnabled} aria-label="Enabled" />
                Enabled on boot
              </label>
              <div className="flex items-center gap-2">
                <label htmlFor="server-rpm" className="text-xs text-fg-muted">
                  Rate limit (RPM)
                </label>
                <Input
                  id="server-rpm"
                  type="number"
                  min={1}
                  step={1}
                  value={rpm}
                  onChange={(event) => setRpm(event.target.value)}
                  className="h-8 w-24 tabular font-mono text-xs"
                />
              </div>
            </div>
          </>
        ) : (
          <>
            <Field label="Endpoint URL" htmlFor="server-url" hint="Streamable HTTP or SSE MCP endpoint on the remote host.">
              <Input
                id="server-url"
                value={url}
                onChange={(event) => setUrl(event.target.value)}
                placeholder="https://example.internal/mcp"
                spellCheck={false}
                className="font-mono text-xs"
              />
            </Field>
            <Field
              label="Headers"
              htmlFor="server-headers"
              hint="One KEY=VALUE per line. Secret header values are masked when read back."
            >
              <Textarea
                id="server-headers"
                value={headersText}
                onChange={(event) => setHeadersText(event.target.value)}
                rows={4}
                placeholder="Authorization=Bearer …"
                spellCheck={false}
              />
            </Field>
            <div className="flex items-center gap-2">
              <label htmlFor="server-rpm" className="text-xs text-fg-muted">
                Rate limit (RPM)
              </label>
              <Input
                id="server-rpm"
                type="number"
                min={1}
                step={1}
                value={rpm}
                onChange={(event) => setRpm(event.target.value)}
                className="h-8 w-24 tabular font-mono text-xs"
              />
            </div>
          </>
        )}
      </form>
    </Modal>
  )
}
