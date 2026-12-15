'use client'

import { useEffect, useState } from 'react'
import { CircleAlert, RefreshCw, ScrollText } from 'lucide-react'
import { getServerLogs } from '@/lib/admin'
import type { ServerInfo } from '@/lib/types'
import { errorMessage } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { CodeBlock } from '@/components/ui/code-block'
import { EmptyState } from '@/components/ui/empty-state'
import { Sheet } from '@/components/ui/sheet'
import { Skeleton } from '@/components/ui/empty-state'

export interface LogsSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  server: ServerInfo | null
}

export function LogsSheet({ open, onOpenChange, server }: LogsSheetProps) {
  const serverId = server?.id ?? null
  const [lines, setLines] = useState<string[]>([])
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)

  useEffect(() => {
    if (!open || !serverId) return
    let cancelled = false
    setLoading(true)
    setError(null)
    setLines([])
    getServerLogs(serverId)
      .then((result) => {
        if (cancelled) return
        setLines(result)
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
  }, [open, reloadKey, serverId])

  const label = server ? server.title || server.id : 'Server'

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title={`${label} · Logs`}
      description="Last 200 lines of stderr captured from this provider process."
      widthClass="w-full max-w-[720px]"
      testId="logs-sheet"
      headerExtra={
        <Button
          variant="ghost"
          size="sm"
          className="h-7 px-2"
          onClick={() => setReloadKey((value) => value + 1)}
          disabled={loading}
          aria-label="Refresh logs"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} aria-hidden="true" />
          Refresh
        </Button>
      }
    >
      {loading ? (
        <div className="space-y-2">
          {Array.from({ length: 10 }).map((_, index) => (
            <Skeleton key={index} className="h-4 w-full" />
          ))}
        </div>
      ) : error ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2.5 text-xs text-status-error"
        >
          <span className="flex items-center gap-2">
            <CircleAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            Could not read logs: {error}
          </span>
          <Button variant="secondary" size="sm" onClick={() => setReloadKey((value) => value + 1)}>
            Retry
          </Button>
        </div>
      ) : lines.length === 0 ? (
        <EmptyState
          icon={<ScrollText className="h-4 w-4" aria-hidden="true" />}
          title="No log output captured yet"
          description="Many MCP servers stay silent on stderr, so an empty buffer is normal. Trigger a probe or restart this server and check again."
        />
      ) : (
        <CodeBlock
          code={lines.join('\n')}
          filename="stderr · last 200 lines"
          copyTestId="logs-copy"
          copyLabel="Copy logs"
          maxHeightClass="max-h-[64vh]"
        />
      )}
    </Sheet>
  )
}
