'use client'

import { useState, type FormEvent } from 'react'
import { ArrowRight, CircleAlert, Eye, EyeOff, KeyRound, ShieldCheck } from 'lucide-react'
import { ApiError, fetchSession, setStoredToken } from '@/lib/api'
import { errorMessage } from '@/lib/utils'
import type { SessionInfo } from '@/lib/types'
import { BrandMark } from './brand'
import { ThemeToggle } from './theme-toggle'
import { Button } from './ui/button'
import { CodeBlock } from './ui/code-block'
import { Input } from './ui/input'

const REVEAL_COMMAND = 'mcp-prism token list --reveal'

export interface LoginGateProps {
  onAuthenticated: (session: SessionInfo) => void
  notice?: string | null
}

export function LoginGate({ onAuthenticated, notice }: LoginGateProps) {
  const [token, setToken] = useState('')
  const [showToken, setShowToken] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [submitting, setSubmitting] = useState(false)

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (submitting) return
    const candidate = token.trim()
    if (!candidate) {
      setError('Paste an admin token to continue.')
      return
    }
    setSubmitting(true)
    setError(null)
    try {
      const session = await fetchSession(candidate)
      if (session.authenticated && session.kind === 'admin') {
        setStoredToken(candidate)
        onAuthenticated(session)
        return
      }
      if (session.authenticated) {
        setError(
          `That token is a ${session.kind ?? 'non-admin'} token. The Studio requires an admin token.`,
        )
        return
      }
      setError('Token was not accepted. Check the value and try again.')
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setError('Token was rejected (401). Check the value and try again.')
      } else if (err instanceof ApiError && err.status === 0) {
        setError('Cannot reach the gateway. Check that the service is running and retry.')
      } else {
        setError(`Sign-in failed: ${errorMessage(err)}`)
      }
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      data-testid="login-gate"
      className="prism-dot-grid relative flex min-h-screen w-full flex-col overflow-hidden bg-bg"
    >
      <div className="pointer-events-none absolute inset-x-0 top-0 h-[420px] prism-hero-glow" aria-hidden="true" />
      <header className="relative z-10 flex items-center justify-between px-5 py-4 sm:px-8">
        <span className="flex items-center gap-2.5">
          <BrandMark className="h-8 w-8" />
          <span className="flex flex-col leading-none">
            <span className="text-[13px] font-semibold tracking-tight text-fg">MCP Prism</span>
            <span className="mt-1 font-mono text-[10px] uppercase tracking-[0.18em] text-fg-muted/75">
              Studio · Admin
            </span>
          </span>
        </span>
        <ThemeToggle className="border-border bg-surface/70" />
      </header>

      <main className="relative z-10 flex flex-1 items-center justify-center px-4 pb-12 pt-4">
        <div className="w-full max-w-[440px]">
          <div
            data-testid="login-card"
            className="relative overflow-hidden rounded-2xl border border-border bg-surface p-6 shadow-2xl shadow-black/40 sm:p-7"
          >
            <div
              className="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-accent/50 to-transparent"
              aria-hidden="true"
            />
            <div className="mb-5 flex items-center gap-3">
              <span className="flex h-10 w-10 items-center justify-center rounded-xl border border-border bg-elevated">
                <ShieldCheck className="h-5 w-5 text-accent" aria-hidden="true" />
              </span>
              <div>
                <p className="font-mono text-[10px] font-medium uppercase tracking-[0.2em] text-fg-muted/70">
                  Admin access
                </p>
                <h1 className="mt-0.5 text-[19px] font-semibold leading-tight tracking-tight text-fg">
                  Sign in to MCP Prism Studio
                </h1>
              </div>
            </div>
            <p className="text-[13px] leading-relaxed text-fg-muted">
              This console manages servers, access tokens, cache and updates for your local
              gateway. Sign in with an admin token from the host.
            </p>

            {notice ? (
              <div
                role="status"
                className="mt-4 flex items-start gap-2 rounded-lg border border-status-degraded/30 bg-status-degraded/10 px-3 py-2 text-xs leading-relaxed text-status-degraded"
              >
                <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span>{notice}</span>
              </div>
            ) : null}

            <form onSubmit={handleSubmit} className="mt-5 flex flex-col gap-3" noValidate>
              <div className="flex flex-col gap-1.5">
                <label htmlFor="admin-token" className="text-xs font-medium text-fg-muted">
                  Admin token
                </label>
                <div className="relative">
                  <KeyRound
                    className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-muted/70"
                    aria-hidden="true"
                  />
                  <Input
                    id="admin-token"
                    data-testid="admin-token-input"
                    type={showToken ? 'text' : 'password'}
                    value={token}
                    onChange={(event) => {
                      setToken(event.target.value)
                      if (error) setError(null)
                    }}
                    placeholder="Paste admin token…"
                    autoComplete="off"
                    autoCorrect="off"
                    autoCapitalize="off"
                    spellCheck={false}
                    autoFocus
                    aria-invalid={error ? true : undefined}
                    aria-describedby={error ? 'login-error' : undefined}
                    className="h-10 pl-9 pr-10 font-mono text-xs"
                  />
                  <button
                    type="button"
                    onClick={() => setShowToken((value) => !value)}
                    aria-label={showToken ? 'Hide token' : 'Show token'}
                    className="absolute right-1.5 top-1/2 flex h-7 w-7 -translate-y-1/2 items-center justify-center rounded-md text-fg-muted transition-colors hover:bg-elevated hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
                  >
                    {showToken ? (
                      <EyeOff className="h-3.5 w-3.5" aria-hidden="true" />
                    ) : (
                      <Eye className="h-3.5 w-3.5" aria-hidden="true" />
                    )}
                  </button>
                </div>
              </div>

              {error ? (
                <div
                  id="login-error"
                  role="alert"
                  data-testid="login-error"
                  className="flex items-start gap-2 rounded-lg border border-status-error/30 bg-status-error/10 px-3 py-2 text-xs leading-relaxed text-status-error"
                >
                  <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>{error}</span>
                </div>
              ) : null}

              <Button
                type="submit"
                variant="primary"
                size="md"
                loading={submitting}
                data-testid="login-submit"
                className="h-10 w-full"
              >
                {submitting ? 'Verifying token…' : 'Continue to Studio'}
                {!submitting ? <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" /> : null}
              </Button>
            </form>

            <div className="mt-5 border-t border-border pt-4">
              <p className="flex items-center gap-1.5 text-xs font-medium text-fg">
                <KeyRound className="h-3.5 w-3.5 text-fg-muted" aria-hidden="true" />
                Recover access
              </p>
              <p className="mt-1.5 text-xs leading-relaxed text-fg-muted">
                Run this on the gateway host to reveal an admin token, then paste it above:
              </p>
              <CodeBlock
                code={REVEAL_COMMAND}
                filename="host shell"
                copyTestId="login-copy-command"
                className="mt-2"
                maxHeightClass="max-h-24"
              />
              <p className="mt-2.5 text-[11px] leading-relaxed text-fg-muted/85">
                Tokens live server-side in <code className="font-mono text-fg-muted">config/prism/tokens.json</code>{' '}
                and are never bundled into the console. The first admin token is also printed in
                the service log on boot.
              </p>
            </div>
          </div>
          <p className="mt-4 text-center font-mono text-[10px] uppercase tracking-[0.18em] text-fg-muted/60">
            Local admin plane · /api/v1/admin
          </p>
        </div>
      </main>
    </div>
  )
}
