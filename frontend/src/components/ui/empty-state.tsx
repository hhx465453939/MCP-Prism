import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export interface EmptyStateProps {
  icon?: ReactNode
  title: string
  description?: ReactNode
  action?: ReactNode
  className?: string
}

export function EmptyState({ icon, title, description, action, className }: EmptyStateProps) {
  return (
    <div
      className={cn(
        'flex flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-border px-6 py-10 text-center',
        className,
      )}
    >
      {icon ? (
        <span className="flex h-9 w-9 items-center justify-center rounded-lg border border-border bg-elevated text-fg-muted">
          {icon}
        </span>
      ) : null}
      <p className="text-[13px] font-medium text-fg">{title}</p>
      {description ? <p className="max-w-md text-xs leading-relaxed text-fg-muted">{description}</p> : null}
      {action ? <div className="mt-2">{action}</div> : null}
    </div>
  )
}

export function Skeleton({ className }: { className?: string }) {
  return <div className={cn('prism-skeleton rounded-md', className)} aria-hidden="true" />
}
