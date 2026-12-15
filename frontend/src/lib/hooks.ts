import { useCallback, useEffect, useRef, useState } from 'react'
import { errorMessage } from './utils'

export interface PolledResult<T> {
  data: T | null
  setData: (updater: T | null | ((previous: T | null) => T | null)) => void
  error: string | null
  loading: boolean
  lastUpdated: Date | null
  refresh: () => void
}

/**
 * Fetch on mount and optionally re-fetch on an interval. `intervalMs <= 0`
 * loads once (manual refresh still works via `refresh()`), which lets a page
 * flip auto-refresh on/off by changing the interval. Errors are kept local and
 * never become unhandled rejections; aborted requests are ignored.
 */
export function usePolled<T>(
  loader: (signal: AbortSignal) => Promise<T>,
  intervalMs: number,
): PolledResult<T> {
  const [data, setData] = useState<T | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const [lastUpdated, setLastUpdated] = useState<Date | null>(null)
  const [tick, setTick] = useState(0)

  const loaderRef = useRef(loader)
  useEffect(() => {
    loaderRef.current = loader
  })

  useEffect(() => {
    const controller = new AbortController()
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | null = null

    const run = async (): Promise<void> => {
      try {
        const result = await loaderRef.current(controller.signal)
        if (!cancelled) {
          setData(result)
          setError(null)
          setLastUpdated(new Date())
        }
      } catch (err) {
        if (cancelled) return
        if (err instanceof DOMException && err.name === 'AbortError') return
        setError(errorMessage(err))
      } finally {
        if (!cancelled) {
          setLoading(false)
          if (intervalMs > 0) {
            timer = setTimeout(() => {
              void run()
            }, intervalMs)
          }
        }
      }
    }

    void run()
    return () => {
      cancelled = true
      controller.abort()
      if (timer) clearTimeout(timer)
    }
  }, [intervalMs, tick])

  const refresh = useCallback(() => {
    setTick((value) => value + 1)
  }, [])

  return { data, setData, error, loading, lastUpdated, refresh }
}
