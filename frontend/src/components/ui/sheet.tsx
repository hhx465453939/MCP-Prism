'use client'

import type { ReactNode } from 'react'
import * as DialogPrimitive from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import { cn } from '@/lib/utils'

export interface SheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: ReactNode
  description?: ReactNode
  children: ReactNode
  footer?: ReactNode
  /** Tailwind width classes for the panel (defaults to a 720px console drawer). */
  widthClass?: string
  className?: string
  bodyClassName?: string
  testId?: string
  headerExtra?: ReactNode
}

/** Right-hand slide-over built on Radix Dialog (focus trap + escape + scroll lock). */
export function Sheet({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  widthClass = 'w-full max-w-[720px]',
  className,
  bodyClassName,
  testId,
  headerExtra,
}: SheetProps) {
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="prism-overlay fixed inset-0 z-[60] bg-black/60 backdrop-blur-[2px]" />
        <DialogPrimitive.Content
          data-testid={testId}
          className={cn(
            'prism-sheet-right fixed inset-y-0 right-0 z-[61] flex h-full flex-col overflow-hidden border-l border-border-strong bg-surface shadow-2xl shadow-black/50 focus:outline-none',
            widthClass,
            className,
          )}
        >
          <div className="flex shrink-0 items-start justify-between gap-4 border-b border-border bg-surface px-5 py-4">
            <div className="min-w-0">
              <DialogPrimitive.Title className="truncate text-sm font-semibold tracking-tight text-fg">
                {title}
              </DialogPrimitive.Title>
              {description ? (
                <DialogPrimitive.Description className="mt-0.5 text-xs leading-relaxed text-fg-muted">
                  {description}
                </DialogPrimitive.Description>
              ) : (
                <DialogPrimitive.Description className="sr-only">
                  {typeof title === 'string' ? title : 'Details'}
                </DialogPrimitive.Description>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {headerExtra}
              <DialogPrimitive.Close
                aria-label="Close panel"
                className="flex h-7 w-7 items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
              >
                <X className="h-4 w-4" aria-hidden="true" />
              </DialogPrimitive.Close>
            </div>
          </div>
          <div className={cn('min-h-0 flex-1', bodyClassName ?? 'overflow-y-auto px-5 py-4')}>{children}</div>
          {footer ? (
            <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-border bg-surface px-5 py-3">
              {footer}
            </div>
          ) : null}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}
