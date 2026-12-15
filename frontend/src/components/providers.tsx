'use client'

import type { ReactNode } from 'react'
import { Toaster } from 'sonner'
import { AppShell } from './app-shell'
import { ThemeProvider, useTheme } from './theme-provider'
import { TooltipProvider } from './ui/tooltip'

function ThemedToaster() {
  const { theme } = useTheme()
  return (
    <Toaster
      position="bottom-right"
      theme={theme}
      duration={3600}
      offset={16}
      toastOptions={{ className: 'font-sans' }}
    />
  )
}

export function Providers({ children }: { children: ReactNode }) {
  return (
    <ThemeProvider>
      <TooltipProvider delayDuration={250}>
        <AppShell>{children}</AppShell>
        <ThemedToaster />
      </TooltipProvider>
    </ThemeProvider>
  )
}
