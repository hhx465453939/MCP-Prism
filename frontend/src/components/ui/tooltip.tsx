'use client'

import type { ReactNode } from 'react'
import * as TooltipPrimitive from '@radix-ui/react-tooltip'

export const TooltipProvider = TooltipPrimitive.Provider

export interface TooltipProps {
  content: ReactNode
  children: ReactNode
  side?: 'top' | 'right' | 'bottom' | 'left'
  delay?: number
  align?: 'start' | 'center' | 'end'
}

export function Tooltip({ content, children, side = 'top', delay = 250, align = 'center' }: TooltipProps) {
  if (content === null || content === undefined || content === '') {
    return <>{children}</>
  }
  return (
    <TooltipPrimitive.Root delayDuration={delay}>
      <TooltipPrimitive.Trigger asChild>{children}</TooltipPrimitive.Trigger>
      <TooltipPrimitive.Portal>
        <TooltipPrimitive.Content
          side={side}
          align={align}
          sideOffset={6}
          collisionPadding={8}
          className="z-[90] max-w-xs rounded-md border border-border-strong bg-elevated px-2 py-1 text-[11px] leading-snug text-fg shadow-xl shadow-black/30"
        >
          {content}
          <TooltipPrimitive.Arrow className="fill-[var(--border-strong)]" />
        </TooltipPrimitive.Content>
      </TooltipPrimitive.Portal>
    </TooltipPrimitive.Root>
  )
}
