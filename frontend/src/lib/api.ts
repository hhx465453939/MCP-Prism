// Same-origin API client for the Admin REST plane.
//
// Auth model: an admin token lives in localStorage (set by the login gate) and
// is sent as `Authorization: Bearer <token>`. Every admin endpoint except
// `/api/v1/admin/session` requires it. A 401 on a stored-token request
// broadcasts `prism:unauthorized` so the shell can drop back to the login gate
// without a full page reload.

import type { SessionInfo } from './types'

export const TOKEN_STORAGE_KEY = 'mcp_prism_panel_token'
export const UNAUTHORIZED_EVENT = 'prism:unauthorized'

export class ApiError extends Error {
  readonly status: number
  readonly detail: string

  constructor(status: number, message: string, detail = '') {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.detail = detail
  }
}

export function getStoredToken(): string {
  if (typeof window === 'undefined') return ''
  try {
    return window.localStorage.getItem(TOKEN_STORAGE_KEY) ?? ''
  } catch {
    return ''
  }
}

export function setStoredToken(token: string): void {
  if (typeof window === 'undefined') return
  try {
    const trimmed = token.trim()
    if (trimmed) {
      window.localStorage.setItem(TOKEN_STORAGE_KEY, trimmed)
    } else {
      window.localStorage.removeItem(TOKEN_STORAGE_KEY)
    }
  } catch {
    // Storage can be unavailable (private mode); the in-memory gate still works.
  }
}

export interface ApiInit {
  /** Override the stored token for this request. `''` sends no Authorization header. */
  token?: string
  signal?: AbortSignal
}

interface RequestOptions extends ApiInit {
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'
  body?: unknown
}

function authHeader(init: ApiInit): Record<string, string> {
  const token = init.token !== undefined ? init.token : getStoredToken()
  return token ? { Authorization: `Bearer ${token}` } : {}
}

function isAbortError(error: unknown): boolean {
  return error instanceof DOMException && error.name === 'AbortError'
}

async function request(path: string, options: RequestOptions): Promise<Response> {
  const method = options.method ?? 'GET'
  const headers: Record<string, string> = {
    Accept: 'application/json',
    ...authHeader(options),
  }
  let body: string | undefined
  if (options.body !== undefined) {
    headers['Content-Type'] = 'application/json'
    body = JSON.stringify(options.body)
  }

  let response: Response
  try {
    response = await fetch(path, {
      method,
      headers,
      body,
      signal: options.signal,
      cache: 'no-store',
      credentials: 'same-origin',
    })
  } catch (error) {
    if (isAbortError(error)) throw error
    throw new ApiError(0, `Network error — is the gateway reachable? (${path})`)
  }

  if (!response.ok) {
    let detail = ''
    try {
      detail = (await response.text()).slice(0, 400)
    } catch {
      // Ignore unreadable error bodies.
    }
    const message = detail ? `HTTP ${response.status} · ${detail}` : `HTTP ${response.status}`
    const usingStoredToken = options.token === undefined
    if (response.status === 401 && usingStoredToken && typeof window !== 'undefined') {
      window.dispatchEvent(new CustomEvent(UNAUTHORIZED_EVENT))
    }
    throw new ApiError(response.status, message, detail)
  }

  return response
}

async function parseJson<T>(response: Response): Promise<T> {
  if (response.status === 204) return undefined as T
  const text = await response.text()
  if (!text) return undefined as T
  try {
    return JSON.parse(text) as T
  } catch {
    throw new ApiError(response.status, 'Gateway returned a non-JSON response')
  }
}

export async function apiGet<T>(path: string, init: ApiInit = {}): Promise<T> {
  const response = await request(path, { ...init, method: 'GET' })
  return parseJson<T>(response)
}

export async function apiPost<T>(path: string, body: unknown = {}, init: ApiInit = {}): Promise<T> {
  const response = await request(path, { ...init, method: 'POST', body })
  return parseJson<T>(response)
}

export async function apiPut<T>(path: string, body: unknown = {}, init: ApiInit = {}): Promise<T> {
  const response = await request(path, { ...init, method: 'PUT', body })
  return parseJson<T>(response)
}

export async function apiPatch<T>(path: string, body: unknown = {}, init: ApiInit = {}): Promise<T> {
  const response = await request(path, { ...init, method: 'PATCH', body })
  return parseJson<T>(response)
}

export async function apiDelete<T>(path: string, init: ApiInit = {}): Promise<T> {
  const response = await request(path, { ...init, method: 'DELETE' })
  return parseJson<T>(response)
}

/** Plain-text GET (Prometheus exposition or similar). */
export async function apiText(path: string, init: ApiInit = {}): Promise<string> {
  const response = await request(path, { ...init, method: 'GET' })
  return response.text()
}

/**
 * Probe the session. Without an override the stored token (if any) is sent;
 * with a candidate token the login gate can validate before persisting it.
 */
export async function fetchSession(candidateToken?: string): Promise<SessionInfo> {
  const raw = await apiGet<Partial<SessionInfo>>('/api/v1/admin/session', {
    token: candidateToken,
  })
  return {
    authenticated: raw.authenticated === true,
    kind: raw.kind === 'admin' || raw.kind === 'client' ? raw.kind : null,
    label: typeof raw.label === 'string' ? raw.label : null,
    require_client_key: raw.require_client_key === true,
  }
}

/** Trigger a browser download from an in-memory string (static export friendly). */
export function downloadTextFile(filename: string, content: string, mime = 'application/json'): void {
  if (typeof window === 'undefined') return
  const blob = new Blob([content], { type: `${mime};charset=utf-8` })
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = filename
  anchor.style.display = 'none'
  document.body.appendChild(anchor)
  anchor.click()
  document.body.removeChild(anchor)
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}
