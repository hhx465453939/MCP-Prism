'use client'

import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Check, Copy } from 'lucide-react'
import { toast } from 'sonner'
import { copyText } from '@/lib/clipboard'
import { cn } from '@/lib/utils'

export interface CodeBlockProps {
  code: string
  filename?: ReactNode
  className?: string
  maxHeightClass?: string
  copyable?: boolean
  copyTestId?: string
  copyLabel?: string
  actions?: ReactNode
  mono?: boolean
}

export function CodeBlock({
  code,
  filename,
  className,
  maxHeightClass = 'max-h-72',
  copyable = true,
  copyTestId,
  copyLabel = 'Copy',
  actions,
  mono = true,
}: CodeBlockProps) {
  const [copied, setCopied] = useState(false)
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null)

  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current)
    }
  }, [])

  const handleCopy = async () => {
    const ok = await copyText(code)
    if (!ok) {
      toast.error('Copy failed', { description: 'Clipboard access was blocked — select the text and copy manually.' })
      return
    }
    setCopied(true)
    toast.success('Copied to clipboard')
    if (timerRef.current) clearTimeout(timerRef.current)
    timerRef.current = setTimeout(() => setCopied(false), 1600)
  }

  const showHeader = Boolean(filename) || copyable || Boolean(actions)

  return (
    <div className={cn('overflow-hidden rounded-lg border border-border bg-bg/70', className)}>
      {showHeader ? (
        <div className="flex items-center justify-between gap-2 border-b border-border bg-surface/60 px-3 py-1.5">
          <span className="min-w-0 truncate font-mono text-[11px] text-fg-muted">{filename ?? 'snippet'}</span>
          <div className="flex shrink-0 items-center gap-1">
            {actions}
            {copyable ? (
              <button
                type="button"
                data-testid={copyTestId}
                onClick={() => {
                  void handleCopy()
                }}
                aria-label={copied ? 'Copied' : copyLabel}
                className="inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-[11px] font-medium text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
              >
                {copied ? (
                  <Check className="h-3 w-3 text-accent" aria-hidden="true" />
                ) : (
                  <Copy className="h-3 w-3" aria-hidden="true" />
                )}
                <span>{copied ? 'Copied' : copyLabel}</span>
              </button>
            ) : null}
          </div>
        </div>
      ) : null}
      <pre
        className={cn(
          'overflow-auto p-3 text-[11.5px] leading-relaxed text-fg/90',
          mono ? 'font-mono' : 'font-sans',
          maxHeightClass,
        )}
      >
        <code className="whitespace-pre">{code}</code>
      </pre>
    </div>
  )
}
