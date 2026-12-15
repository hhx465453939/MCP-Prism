import { cn } from '@/lib/utils'

export function BrandMark({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
      className={cn('h-7 w-7 shrink-0', className)}
    >
      <rect
        x="0.75"
        y="0.75"
        width="30.5"
        height="30.5"
        rx="8"
        fill="var(--surface-elevated)"
        stroke="var(--border-strong)"
        strokeWidth="1"
      />
      <path
        d="M15.5 6.5 L24.5 21.5 H6.5 Z"
        stroke="var(--accent)"
        strokeWidth="1.9"
        strokeLinejoin="round"
      />
      <path d="M15.5 11.5 L20.5 19.5 H10.5 Z" fill="var(--accent)" />
      <path d="M21.5 17.5 L28 19.5" stroke="var(--fg)" strokeWidth="1.7" strokeLinecap="round" />
      <path d="M21.5 20.5 L28.5 24.5" stroke="var(--status-degraded)" strokeWidth="1.7" strokeLinecap="round" />
      <path
        d="M21.5 23.5 L27 28"
        stroke="var(--fg)"
        strokeOpacity="0.55"
        strokeWidth="1.7"
        strokeLinecap="round"
      />
    </svg>
  )
}

export function BrandLockup({ className, subtitle = 'Studio' }: { className?: string; subtitle?: string }) {
  return (
    <span className={cn('flex items-center gap-2.5', className)}>
      <BrandMark />
      <span className="flex flex-col leading-none">
        <span className="text-[13px] font-semibold tracking-tight text-fg">MCP Prism</span>
        <span className="mt-0.5 font-mono text-[10px] uppercase tracking-[0.16em] text-fg-muted/80">
          {subtitle}
        </span>
      </span>
    </span>
  )
}
