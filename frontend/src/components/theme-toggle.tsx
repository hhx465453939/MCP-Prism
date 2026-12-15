'use client'

import { Moon, Sun } from 'lucide-react'
import { cn } from '@/lib/utils'
import { useTheme } from './theme-provider'
import { Tooltip } from './ui/tooltip'

export function ThemeToggle({ className }: { className?: string }) {
  const { theme, toggleTheme } = useTheme()
  const next = theme === 'dark' ? 'light' : 'dark'
  return (
    <Tooltip content={`Switch to ${next} theme`}>
      <button
        type="button"
        data-testid="theme-toggle"
        aria-label={`Switch to ${next} theme`}
        onClick={toggleTheme}
        className={cn(
          'flex h-8 w-8 items-center justify-center rounded-lg border border-transparent text-fg-muted transition-colors hover:border-border hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
          className,
        )}
      >
        {theme === 'dark' ? (
          <Sun className="h-4 w-4" aria-hidden="true" />
        ) : (
          <Moon className="h-4 w-4" aria-hidden="true" />
        )}
      </button>
    </Tooltip>
  )
}
