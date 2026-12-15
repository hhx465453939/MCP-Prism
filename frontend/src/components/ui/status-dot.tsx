import type { HTMLAttributes } from 'react'
import { cn } from '@/lib/utils'

export type StatusTone = 'healthy' | 'degraded' | 'error' | 'neutral' | 'accent'

const TONE_BG: Record<StatusTone, string> = {
  healthy: 'bg-status-healthy',
  degraded: 'bg-status-degraded',
  error: 'bg-status-error',
  neutral: 'bg-status-neutral',
  accent: 'bg-accent',
}

export interface StatusDotProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: StatusTone
  pulse?: boolean
}

export function StatusDot({ tone = 'neutral', pulse = false, className, ...props }: StatusDotProps) {
  return (
    <span
      className={cn('relative inline-flex h-2 w-2 shrink-0', className)}
      {...props}
    >
      {pulse ? (
        <span
          className={cn('prism-pulse-ring absolute inline-flex h-full w-full rounded-full', TONE_BG[tone])}
          aria-hidden="true"
        />
      ) : null}
      <span className={cn('relative inline-flex h-2 w-2 rounded-full', TONE_BG[tone])} />
    </span>
  )
}
