'use client'

import { formatMs } from '@/lib/format'
import { cn } from '@/lib/utils'

export interface LatencySparklineProps {
  /** Call latency samples in milliseconds, oldest → newest. */
  points: number[]
  className?: string
}

/**
 * Lightweight pure-SVG latency sparkline (no charting library). Designed for
 * tight developer-console cards: hairline grid, emerald stroke, soft fill.
 */
export function LatencySparkline({ points, className }: LatencySparklineProps) {
  const data = points.slice(-80).filter((value) => Number.isFinite(value))

  if (data.length < 2) {
    return (
      <div
        data-testid="latency-sparkline-empty"
        className={cn(
          'flex h-[140px] items-center justify-center rounded-lg border border-dashed border-border text-xs text-fg-muted',
          className,
        )}
      >
        Not enough calls captured yet to plot latency.
      </div>
    )
  }

  const W = 600
  const H = 140
  const padX = 8
  const padTop = 12
  const padBottom = 14
  const max = Math.max(...data, 1)
  const average = data.reduce((sum, value) => sum + value, 0) / data.length

  const xFor = (index: number): number => padX + (index / (data.length - 1)) * (W - padX * 2)
  const yFor = (value: number): number => padTop + (1 - value / max) * (H - padTop - padBottom)

  const linePath = data
    .map((value, index) => `${index === 0 ? 'M' : 'L'}${xFor(index).toFixed(1)} ${yFor(value).toFixed(1)}`)
    .join(' ')
  const areaPath = `${linePath} L${xFor(data.length - 1).toFixed(1)} ${H - padBottom} L${xFor(0).toFixed(1)} ${H - padBottom} Z`

  return (
    <div className={cn('w-full', className)} data-testid="latency-sparkline">
      <svg
        viewBox={`0 0 ${W} ${H}`}
        preserveAspectRatio="none"
        className="h-[140px] w-full overflow-visible"
        role="img"
        aria-label={`Latency sparkline for the last ${data.length} calls, max ${formatMs(max)}, average ${formatMs(average)}`}
      >
        <defs>
          <linearGradient id="prism-latency-fill" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.26" />
            <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
          </linearGradient>
        </defs>
        {[0.25, 0.5, 0.75].map((fraction) => {
          const y = padTop + fraction * (H - padTop - padBottom)
          return (
            <line
              key={fraction}
              x1={padX}
              x2={W - padX}
              y1={y}
              y2={y}
              stroke="var(--border)"
              strokeDasharray="3 5"
              strokeWidth="1"
              vectorEffect="non-scaling-stroke"
            />
          )
        })}
        <line
          x1={padX}
          x2={W - padX}
          y1={yFor(average)}
          y2={yFor(average)}
          stroke="var(--fg-muted)"
          strokeOpacity="0.45"
          strokeDasharray="2 4"
          strokeWidth="1"
          vectorEffect="non-scaling-stroke"
        />
        <path d={areaPath} fill="url(#prism-latency-fill)" />
        <path
          d={linePath}
          fill="none"
          stroke="var(--accent)"
          strokeWidth="2"
          strokeLinejoin="round"
          strokeLinecap="round"
          vectorEffect="non-scaling-stroke"
        />
      </svg>
      <div className="mt-1 flex flex-wrap items-center justify-between gap-2 font-mono text-[10px] text-fg-muted/70">
        <span>oldest → newest · last {data.length} calls</span>
        <span>
          avg {formatMs(average)} · max {formatMs(max)}
        </span>
      </div>
    </div>
  )
}
