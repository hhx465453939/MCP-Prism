import type { HTMLAttributes } from 'react'
import { cn } from '@/lib/utils'

export type BadgeTone = 'neutral' | 'accent' | 'degraded' | 'error' | 'outline' | 'muted'

const TONES: Record<BadgeTone, string> = {
  neutral: 'border-border bg-elevated text-fg-muted',
  accent: 'border-accent/25 bg-accent/10 text-accent',
  degraded: 'border-status-degraded/30 bg-status-degraded/10 text-status-degraded',
  error: 'border-status-error/30 bg-status-error/10 text-status-error',
  outline: 'border-border-strong bg-transparent text-fg-muted',
  muted: 'border-transparent bg-elevated text-fg-muted',
}

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone
}

export function Badge({ tone = 'neutral', className, children, ...props }: BadgeProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 whitespace-nowrap rounded-md border px-1.5 py-0.5 text-[11px] font-medium leading-none',
        TONES[tone],
        className,
      )}
      {...props}
    >
      {children}
    </span>
  )
}
