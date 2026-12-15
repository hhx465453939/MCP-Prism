'use client'

import { createContext, useCallback, useContext, useMemo, type ReactNode } from 'react'
import { getInterfaces, getOverview, getServers, getTokens, getUpdateStatus } from '@/lib/admin'
import { usePolled } from '@/lib/hooks'
import type {
  NetInterface,
  Overview,
  ServerInfo,
  TokenInfo,
  UpdateStatus,
} from '@/lib/types'

interface PrismContextValue {
  overview: Overview | null
  overviewError: string | null
  servers: ServerInfo[]
  serversError: string | null
  tokens: TokenInfo[]
  tokensError: string | null
  interfaces: NetInterface[]
  updateStatus: UpdateStatus | null
  refreshOverview: () => void
  refreshServers: () => void
  refreshTokens: () => void
  refreshInterfaces: () => void
  refreshUpdateStatus: () => void
  refreshAll: () => void
  setUpdateStatus: (status: UpdateStatus) => void
}

const PrismContext = createContext<PrismContextValue | null>(null)

const OVERVIEW_INTERVAL = 12_000
const SERVERS_INTERVAL = 12_000
const TOKENS_INTERVAL = 20_000
const UPDATE_INTERVAL = 60_000

export function PrismProvider({ children }: { children: ReactNode }) {
  const overviewPoll = usePolled<Overview>(() => getOverview(), OVERVIEW_INTERVAL)
  const serversPoll = usePolled<ServerInfo[]>(() => getServers(), SERVERS_INTERVAL)
  const tokensPoll = usePolled<TokenInfo[]>(() => getTokens(), TOKENS_INTERVAL)
  const interfacesPoll = usePolled<NetInterface[]>(() => getInterfaces(), 0)
  const updatePoll = usePolled<UpdateStatus>(() => getUpdateStatus(), UPDATE_INTERVAL)

  const refreshOverview = overviewPoll.refresh
  const refreshServers = serversPoll.refresh
  const refreshTokens = tokensPoll.refresh
  const refreshInterfaces = interfacesPoll.refresh
  const refreshUpdateStatus = updatePoll.refresh
  const setUpdateStatus = useCallback(
    (status: UpdateStatus) => {
      updatePoll.setData(status)
    },
    [updatePoll],
  )

  const refreshAll = useCallback(() => {
    refreshOverview()
    refreshServers()
    refreshTokens()
    refreshInterfaces()
    refreshUpdateStatus()
  }, [refreshOverview, refreshServers, refreshTokens, refreshInterfaces, refreshUpdateStatus])

  const value = useMemo<PrismContextValue>(
    () => ({
      overview: overviewPoll.data,
      overviewError: overviewPoll.error,
      servers: serversPoll.data ?? [],
      serversError: serversPoll.error,
      tokens: tokensPoll.data ?? [],
      tokensError: tokensPoll.error,
      interfaces: interfacesPoll.data ?? [],
      updateStatus: updatePoll.data,
      refreshOverview,
      refreshServers,
      refreshTokens,
      refreshInterfaces,
      refreshUpdateStatus,
      refreshAll,
      setUpdateStatus,
    }),
    [
      overviewPoll.data,
      overviewPoll.error,
      serversPoll.data,
      serversPoll.error,
      tokensPoll.data,
      tokensPoll.error,
      interfacesPoll.data,
      updatePoll.data,
      refreshOverview,
      refreshServers,
      refreshTokens,
      refreshInterfaces,
      refreshUpdateStatus,
      refreshAll,
      setUpdateStatus,
    ],
  )

  return <PrismContext.Provider value={value}>{children}</PrismContext.Provider>
}

export function usePrism(): PrismContextValue {
  const context = useContext(PrismContext)
  if (!context) throw new Error('usePrism must be used inside PrismProvider')
  return context
}
