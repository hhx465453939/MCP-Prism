'use client'

import { exposureMeta } from '@/lib/constants'
import type { TokenInfo } from '@/lib/types'
import { Modal } from '@/components/ui/dialog'
import { QuickConnect } from '@/components/quick-connect'

export interface ConnectDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  token: TokenInfo | null
}

/** "Copy Connect Config" dialog: pins one token and reuses the Quick Connect tabs. */
export function ConnectDialog({ open, onOpenChange, token }: ConnectDialogProps) {
  const meta = token ? exposureMeta(token.profile.exposure_mode) : null
  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={token ? `Connect · ${token.label}` : 'Connect'}
      description={
        token && meta
          ? `${meta.badge} profile · pick a reachable host and a client preset, then copy the snippet.`
          : undefined
      }
      className="max-w-3xl"
      testId="connect-dialog"
    >
      {token ? <QuickConnect key={token.id} initialTokenId={token.id} compact /> : null}
    </Modal>
  )
}
