'use client'

import { useEffect, useRef, useState } from 'react'
import { ArrowUpRight, Check, Copy, KeyRound, ShieldAlert } from 'lucide-react'
import { toast } from 'sonner'
import { copyText } from '@/lib/clipboard'
import { Modal } from './ui/dialog'
import { Button } from './ui/button'
import { CodeBlock } from './ui/code-block'

export interface TokenSecret {
  title: string
  token: string
  label?: string
  note?: string
}

export interface TokenSecretDialogProps {
  secret: TokenSecret | null
  onClose: () => void
}

/** One-time plaintext reveal for a freshly created or rotated token. */
export function TokenSecretDialog({ secret, onClose }: TokenSecretDialogProps) {
  const [copied, setCopied] = useState(false)
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null)

  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current)
    }
  }, [])

  useEffect(() => {
    if (!secret) setCopied(false)
  }, [secret])

  const handleCopy = async () => {
    if (!secret) return
    const ok = await copyText(secret.token)
    if (!ok) {
      toast.error('Copy failed', { description: 'Select the token text and copy it manually.' })
      return
    }
    setCopied(true)
    toast.success('Token copied')
    if (timerRef.current) clearTimeout(timerRef.current)
    timerRef.current = setTimeout(() => setCopied(false), 1600)
  }

  return (
    <Modal
      open={Boolean(secret)}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      title={secret?.title ?? 'Token'}
      description="Copy it now — the plaintext is shown only once."
      className="max-w-xl"
      footer={
        <Button variant="primary" size="sm" onClick={onClose}>
          Done
        </Button>
      }
    >
      {secret ? (
        <div className="space-y-4">
          <div className="flex items-start gap-2 rounded-lg border border-status-degraded/30 bg-status-degraded/10 px-3 py-2 text-xs leading-relaxed text-status-degraded">
            <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              This plaintext is shown once{secret.label ? ` for ${secret.label}` : ''}. Closing the
              dialog discards it — token lists only ever show a masked preview.
            </span>
          </div>

          <div>
            <p className="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-fg-muted">
              <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />
              Plaintext token
            </p>
            <CodeBlock
              code={secret.token}
              filename="token"
              copyTestId="copy-secret"
              maxHeightClass="max-h-40"
              actions={
                <button
                  type="button"
                  onClick={() => {
                    void handleCopy()
                  }}
                  aria-label="Copy token"
                  className="inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-[11px] font-medium text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
                >
                  {copied ? (
                    <Check className="h-3 w-3 text-accent" aria-hidden="true" />
                  ) : (
                    <Copy className="h-3 w-3" aria-hidden="true" />
                  )}
                  <span>{copied ? 'Copied' : 'Copy token'}</span>
                </button>
              }
            />
          </div>

          {secret.note ? <p className="text-xs leading-relaxed text-fg-muted">{secret.note}</p> : null}

          <p className="flex items-start gap-1.5 text-[11px] leading-relaxed text-fg-muted/85">
            <ArrowUpRight className="mt-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
            <span>
              Use Copy Connect Config on the token card to get client-ready snippets with this token
              already wired in.
            </span>
          </p>
        </div>
      ) : null}
    </Modal>
  )
}
