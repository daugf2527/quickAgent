import { useCallback, useEffect, useRef, useState } from 'react'
import { ApiError, type AgentEvent, type Task } from './api.ts'
import { useAgentApi } from './host/runtime.tsx'

type Snapshot = {
  events: readonly AgentEvent[]
  next_before_seq: number | null | undefined
  high_water: number
  saved: number
}

// Keep only committed rows, never an unflushed SSE cursor. Entries die with the
// API instance and are used only after getTask and the incremental read succeed.
const histories = new WeakMap<object, Map<string, Snapshot>>()
function remember(api: object, id: string, snapshot: Snapshot) {
  const cache = histories.get(api) ?? new Map<string, Snapshot>()
  histories.set(api, cache)
  cache.delete(id)
  if (snapshot.high_water < 0 || snapshot.events.length > 3000) return
  cache.set(id, snapshot)
  if (cache.size > 5) cache.delete(cache.keys().next().value!)
}

export type Connection = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected'

export function missingTask(cause: unknown): boolean {
  return cause instanceof ApiError && cause.status === 404 && cause.message === 'task not found'
}

export type HistoryPager = { more: boolean; loading: boolean; failed: boolean; load: () => void }

export interface Session {
  readonly history?: HistoryPager | undefined
  readonly task: Task | undefined
  readonly events: readonly AgentEvent[]
  readonly connection: Connection
  readonly error: string | undefined
  /** Re-read the task and follow its stream again, e.g. after sending a prompt. */
  readonly reload: () => void
}

const live = (task: Task): boolean => task.status === 'running' || task.status === 'cancelling'

/**
 * The Rust stream replays events after `since` and ends once the task stops
 * running. A terminal event can precede the task status update, so wait for
 * the status before closing EventSource.
 */
export function useSession(taskId: string | undefined, onSettled: () => void, onMissing?: (id: string) => void, paged = false): Session {
  const api = useAgentApi()
  const [task, setTask] = useState<Task>()
  const [events, setEvents] = useState<readonly AgentEvent[]>([])
  const [connection, setConnection] = useState<Connection>('idle')
  const [error, setError] = useState<string>()
  const generation = useRef(0)
  const failures = useRef(0)
  const lastSeq = useRef(-1)
  const [cursor, setCursor] = useState<number>()
  const [pageState, setPageState] = useState<'idle'|'loading'|'failed'>('idle')
  const reading = useRef<AbortController>()
  const committed = useRef<Snapshot>()
  const commit = useCallback((id: string, events: readonly AgentEvent[], before?: number | null, high?: number) => {
    const snapshot = { events, next_before_seq: before, high_water: high ?? events.at(-1)?.seq ?? -1, saved: Date.now() }
    committed.current = snapshot
    if (paged) remember(api, id, snapshot)
    setEvents(events)
  }, [api, paged])
  const resetHistory = useCallback((before?: number | null) => {
    reading.current?.abort()
    reading.current = undefined
    setPageState('idle')
    setCursor(before ?? undefined)
  }, [])
  const loadOlder = useCallback(() => {
    if (!taskId || taskId !== task?.task_id || cursor === undefined || reading.current) return
    const controller = new AbortController()
    reading.current = controller
    setPageState('loading')
    void api.historyPage(taskId, cursor, AbortSignal.any([controller.signal, AbortSignal.timeout(30000)])).then(page => {
      if (reading.current !== controller) return
      if (page.next_before_seq != null && page.next_before_seq >= cursor) throw Error('invalid history cursor')
      const earlier = page.events.filter(e => e.seq < cursor)
      const current = committed.current!
      commit(taskId, [...earlier, ...current.events], page.next_before_seq, current.high_water)
      setCursor(page.next_before_seq ?? undefined)
      setPageState('idle')
    }).catch(() => {
      if (reading.current === controller) setPageState('failed')
    }).finally(() => {
      if (reading.current === controller) reading.current = undefined
    })
  }, [api, commit, cursor, taskId, task?.task_id])
  const close = useRef<() => void>(() => {})
  const missing = useRef(onMissing)
  missing.current = onMissing
  const settled = useRef(onSettled)
  settled.current = onSettled

  const load = useCallback(async (id: string, run: number) => {
    const stale = () => run !== generation.current
    const recoverMissing = (cause: unknown) => {
      if (stale() || !missing.current || !missingTask(cause)) return false
      close.current()
      missing.current(id)
      return true
    }
    close.current()
    const initial = new AbortController()
    close.current = () => initial.abort()
    try {
      const signal = AbortSignal.any([initial.signal, AbortSignal.timeout(30000)])
      const cached = paged ? histories.get(api)?.get(id) : undefined
      const read = async () => {
        if (!paged || typeof api.historyPage !== 'function') {
          return { events: await api.events(id, signal), next_before_seq: null, high_water: undefined }
        }
        if (cached && Date.now() - cached.saved < 300_000) {
          const delta = await api.eventsAfter(id, cached.high_water, signal)
          if (!delta.reset && (delta.high_water ?? cached.high_water) >= cached.high_water) {
            const extra = delta.events.filter(e => e.seq > cached.high_water)
            return { events: extra.length ? [...cached.events, ...extra] : cached.events,
              next_before_seq: cached.next_before_seq, high_water: delta.high_water ?? extra.at(-1)?.seq ?? cached.high_water }
          }
        }
        return api.historyPage(id, undefined, signal)
      }
      const [nextTask, page] = await Promise.all([api.getTask(id, signal), read()])
      const history = page.events
      if (stale()) return
      failures.current = 0
      setTask(nextTask)
      setError(undefined)
      resetHistory(page.next_before_seq)
      commit(id, history, page.next_before_seq, page.high_water)
      lastSeq.current = page.high_water ?? history.at(-1)?.seq ?? -1
      if (!live(nextTask)) {
        setConnection('idle')
        return
      }
      setConnection('connecting')
      let settling = false
      let outageTimer: number | undefined
      const pending: AgentEvent[] = []
      let flushTimer: number | undefined
      const discardPending = () => {
        if (flushTimer !== undefined) window.clearTimeout(flushTimer)
        flushTimer = undefined
        pending.length = 0
      }
      const flush = () => {
        flushTimer = undefined
        if (stale()) {
          pending.length = 0
          return
        }
        const batch = pending.splice(0)
        const current = committed.current
        if (batch.length && current) commit(id, [...current.events, ...batch], current.next_before_seq)
      }
      let closed = false
      let lastUpdate = Date.now()
      const inactive = () => closed || stale()
      const clearOutage = () => {
        if (outageTimer !== undefined) window.clearTimeout(outageTimer)
        outageTimer = undefined
        setError(undefined)
        setConnection('connected')
      }
      const disconnected = () => {
        if (inactive()) return
        setConnection('reconnecting')
        if (outageTimer === undefined) {
          outageTimer = window.setTimeout(() => {
            if (inactive()) return
            setError('与 Agent 的连接已中断，仍在自动重连。')
          }, 12_000)
        }
      }
      const enqueue = (event: AgentEvent) => {
        if (inactive() || event.seq <= lastSeq.current) return
        lastUpdate = Date.now()
        lastSeq.current = event.seq
        pending.push(event)
        if (flushTimer === undefined) flushTimer = window.setTimeout(flush, 40)
      }
      // A proxy may leave the stream open without delivering events. Read status
      // first so a terminal status always gets a final, newer history snapshot.
      const reconcile = async () => {
        if (inactive() || settling || navigator.onLine === false) return
        settling = true
        try {
          const current = await api.getTask(id, AbortSignal.any([initial.signal, AbortSignal.timeout(8000)]))
          if (inactive()) return
          const cursor = lastSeq.current
          const page = await api.eventsAfter(id, cursor, AbortSignal.any([initial.signal, AbortSignal.timeout(8000)]))
          if (inactive()) return
          if (page.reset) {
            discardPending()
            resetHistory()
            commit(id, page.events, null, page.high_water)
            lastSeq.current = page.high_water ?? page.events.at(-1)?.seq ?? -1
          } else {
            for (const event of page.events) enqueue(event)
          }
          clearOutage()
          setTask(current)
          if (!live(current)) {
            // The stream may have queued a final batch during the HTTP request.
            if (flushTimer !== undefined) window.clearTimeout(flushTimer)
            flush()
            close.current()
            setConnection('idle')
            settled.current()
          }
        } catch (cause) {
          if (!inactive() && !recoverMissing(cause)) disconnected()
        } finally {
          settling = false
        }
      }
      const stop = api.follow(id, lastSeq.current, {
        onOpen: () => { if (!inactive()) clearOutage() },
        onEvent: enqueue,
        onError: () => {
          disconnected()
          void reconcile()
        },
      })
      const offline = () => { disconnected() }
      window.addEventListener('offline', offline)
      const resume = () => {
        if (!document.hidden) void reconcile()
      }
      const timer = window.setInterval(() => {
        if (Date.now() - lastUpdate >= 2000) resume()
      }, 2500)
      document.addEventListener('visibilitychange', resume)
      window.addEventListener('focus', resume)
      window.addEventListener('online', resume)
      close.current = () => {
        closed = true
        window.removeEventListener('offline', offline)
        initial.abort()
        window.clearInterval(timer)
        document.removeEventListener('visibilitychange', resume)
        window.removeEventListener('focus', resume)
        window.removeEventListener('online', resume)
        stop()
        discardPending()
        if (outageTimer !== undefined) window.clearTimeout(outageTimer)
      }
    } catch (cause) {
      initial.abort()
      if (!stale()) histories.get(api)?.delete(id)
      if (!stale() && !recoverMissing(cause)) {
        const transient = cause instanceof TypeError || (cause instanceof DOMException && cause.name === 'TimeoutError')
          || (cause instanceof ApiError && (cause.status >= 500 || cause.status === 408 || cause.status === 429))
        if (transient) {
          const retry = () => { if (!stale()) void load(id, run) }
          const timer = window.setTimeout(retry, Math.min(30000, 2000 * 2 ** Math.min(4, failures.current++)))
          window.addEventListener('online', retry)
          close.current = () => {
            window.clearTimeout(timer)
            window.removeEventListener('online', retry)
          }
        }
        setConnection(transient ? 'reconnecting' : 'disconnected')
        setError(cause instanceof Error ? cause.message : String(cause))
      }
    }
  }, [api, commit, paged, resetHistory])

  useEffect(() => {
    generation.current += 1
    failures.current = 0
    const run = generation.current
    setTask(undefined)
    resetHistory()
    committed.current = undefined
    setEvents([])
    setError(undefined)
    setConnection('idle')
    lastSeq.current = -1
    if (taskId !== undefined) void load(taskId, run)
    return () => {
      generation.current += 1
      reading.current?.abort()
      reading.current = undefined
      close.current()
      close.current = () => {}
    }
  }, [taskId, load])

  const reload = useCallback(() => {
    if (taskId === undefined) return
    generation.current += 1
    resetHistory()
    histories.get(api)?.delete(taskId)
    void load(taskId, generation.current)
  }, [taskId, api, load, resetHistory])

  const history = paged ? { more: cursor !== undefined, loading: pageState === 'loading', failed: pageState === 'failed', load: loadOlder } : undefined
  return { task, events, connection, error, reload, history }
}
