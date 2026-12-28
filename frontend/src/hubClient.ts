export type Account = { id: string; token: string; name: string }
export type AuthMode = 'register' | 'login' | 'upgrade'
export type Kind = 'text' | 'task'
export type Room = { id: string; kind: 'direct' | 'meeting'; name: string; online: boolean; members: number }
export type Message = { seq: number; room_id: string; from: string; sender: string; kind: Kind; text: string; created_at: number }
export type Meeting = { room_id: string; code: string; host: string; expires_at: number }
type Page = { rooms: Room[]; invitations: Meeting[]; active: Meeting | null; messages: Message[]; cursor: number; more: boolean }
type Ok = { ok: true }

export const meetingLink = (code: string) => `${location.origin}/agent/#meeting=${code}`
export function meetingCode(input: string) {
  const value = input.trim()
  const code = value.slice(-12)
  return /^\d{12}$/.test(code) && (value === code || value === meetingLink(code)) ? code : ''
}

export function clientId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, '0')).join('')
}

export class HubError extends Error {
  constructor(message: string, readonly status: number) { super(message) }
}

async function request<T>(op: string, body?: object, token?: string, signal?: AbortSignal): Promise<T> {
  const controller = new AbortController()
  const abort = () => controller.abort()
  signal?.addEventListener('abort', abort)
  const timeout = window.setTimeout(abort, 15000)
  try {
    const headers = new Headers({ Accept: 'application/json' })
    if (body) headers.set('Content-Type', 'application/json')
    if (token) headers.set('Authorization', `Bearer ${token}`)
    const response = await fetch(`/agent/hub/v2/${op}`, {
      method: body ? 'POST' : 'GET', body: body ? JSON.stringify(body) : null,
      headers, signal: controller.signal, cache: 'no-store', redirect: 'error',
    })
    const data = await response.json().catch(() => null)
    if (!response.ok) throw new HubError(data?.error || `Hub HTTP ${response.status}`, response.status)
    if (!data) throw new Error('Hub 响应无效')
    return data
  } finally {
    clearTimeout(timeout)
    signal?.removeEventListener('abort', abort)
  }
}

export const hub = {
  info: (signal: AbortSignal) => request<{ version: number }>('info', undefined, undefined, signal),
  authenticate(mode: AuthMode, name: string, password: string, legacy?: string) {
    if (mode === 'upgrade' && !legacy) throw new Error('找不到旧版凭据')
    return request<Account>(mode, { name, password, kind: 'web' }, mode === 'upgrade' ? legacy : undefined)
  },
  logout: (token: string) => request<Ok>('logout', {}, token),
  create: (token: string) => request<Meeting>('meetings', {}, token),
  close: (token: string, room_id: string) => request<Ok>('meetings/close', { room_id }, token),
  invite: (token: string, room_id: string, name: string) => request<Ok>('meetings/invite', { room_id, name }, token),
  preview: (token: string, code: string, signal: AbortSignal) => request<Meeting>('meetings/preview', { code }, token, signal),
  accept: (token: string, { code, room_id }: Meeting) =>
    request<{ room_id: string }>('meetings/accept', { code, room_id }, token),
  decline: (token: string, { code, room_id }: Meeting) => request<Ok>('meetings/decline', { code, room_id }, token),
  sync: (token: string, after: number, signal: AbortSignal) => request<Page>('sync', { after }, token, signal),
  send: (token: string, room_id: string, client_id: string, kind: Kind, text: string) =>
    request<{ seq: number }>('messages', { room_id, client_id, kind, text }, token),
}
