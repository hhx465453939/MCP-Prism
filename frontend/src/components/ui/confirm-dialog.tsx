'use client'

import { useState, type ReactNode } from 'react'
import { Button } from './button'
import { Modal } from './dialog'

export interface ConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description: ReactNode
  confirmLabel?: string
  cancelLabel?: string
  tone?: 'default' | 'danger'
  onConfirm: () => Promise<boolean | void> | boolean | void
  children?: ReactNode
}

export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel = 'Confirm',
  cancelLabel = 'Cancel',
  tone = 'default',
  onConfirm,
  children,
}: ConfirmDialogProps) {
  const [busy, setBusy] = useState(false)

  const handleConfirm = async () => {
    if (busy) return
    setBusy(true)
    try {
      const result = await onConfirm()
      if (result !== false) onOpenChange(false)
    } catch {
      // The caller is responsible for surfacing the error; keep the dialog open.
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next)
      }}
      title={title}
      description={description}
      className="max-w-md"
      footer={
        <>
          <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)} disabled={busy}>
            {cancelLabel}
          </Button>
          <Button
            variant={tone === 'danger' ? 'danger-solid' : 'primary'}
            size="sm"
            loading={busy}
            onClick={() => {
              void handleConfirm()
            }}
          >
            {confirmLabel}
          </Button>
        </>
      }
    >
      {children ?? <div className="text-xs leading-relaxed text-fg-muted">This action takes effect immediately.</div>}
    </Modal>
  )
}
