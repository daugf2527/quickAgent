import { useCallback, useEffect, useRef, useState } from 'react'
import { type AgentEvent, type Task } from './api.ts'
import { useAgentApi } from './host/runtime.tsx'

export type Connection = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected'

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
export function useSession(taskId: string | undefined, onSettled: () => void): Session {
  const api = useAgentApi()
  const [task, setTask] = useState<Task>()
  const [events, setEvents] = useState<readonly AgentEvent[]>([])
  const [connection, setConnection] = useState<Connection>('idle')
  const [error, setError] = useState<string>()
  const generation = useRef(0)
  const lastSeq = useRef(-1)
  const [cursor, setCursor] = useState<number>()
  const [hasMore, setHasMore] = useState(false)
  const hasMoreRef = useRef(false)
  hasMoreRef.current = hasMore
  const [pageState, setPageState] = useState<'idle' | 'loading' | 'failed'>('idle')
  const reading = useRef<AbortController>()
  const close = useRef<() => void>(() => {})
  const settled = useRef(onSettled)
  settled.current = onSettled

  const resetHistory = useCallback((more: boolean, oldest?: number | null) => {
    reading.current?.abort()
    reading.current = undefined
    setPageState('idle')
    setHasMore(more)
    setCursor(more && oldest != null ? oldest : undefined)
  }, [])

  const loadOlder = useCallback(() => {
    if (!taskId || taskId !== task?.task_id || !hasMore || cursor === undefined || reading.current) return
    const controller = new AbortController()
    reading.current = controller
    setPageState('loading')
    void api.eventsPage(taskId, cursor, controller.signal).then(page => {
      if (reading.current !== controller) return
      const earlier = page.events.filter(e => e.seq < cursor)
      setEvents(current => [...earlier, ...current])
      const more = Boolean(page.has_more && page.oldest_seq != null && page.oldest_seq < cursor)
      setHasMore(more)
      setCursor(more ? page.oldest_seq! : undefined)
      setPageState('idle')
    }).catch(() => {
      if (reading.current === controller) setPageState('failed')
    }).finally(() => {
      if (reading.current === controller) reading.current = undefined
    })
  }, [api, cursor, hasMore, taskId, task?.task_id])

  const load = useCallback(async (id: string, run: number) => {
    const stale = () => run !== generation.current
    close.current()
    close.current = () => {}
    try {
      const [nextTask, page] = await Promise.all([api.getTask(id), api.eventsPage(id, undefined)])
      if (stale()) return
      const history = page.events
      setTask(nextTask)
      setError(undefined)
      setEvents(history)
      resetHistory(Boolean(page.has_more && page.oldest_seq != null), page.oldest_seq)
      lastSeq.current = history.at(-1)?.seq ?? -1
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
        if (batch.length > 0) setEvents(current => [...current, ...batch])
      }
      const stop = api.follow(id, lastSeq.current, {
        onOpen: () => {
          if (stale()) return
          if (outageTimer !== undefined) window.clearTimeout(outageTimer)
          outageTimer = undefined
          setError(undefined)
          setConnection('connected')
        },
        onEvent: (event) => {
          if (stale() || event.seq <= lastSeq.current) return
          lastSeq.current = event.seq
          pending.push(event)
          // One React update per burst, while message components animate
          // independently. Preserve every event and its ordering in history.
          if (flushTimer === undefined) flushTimer = window.setTimeout(flush, 40)
        },
        onError: () => {
          if (stale() || settling) return
          settling = true
          setConnection('reconnecting')
          if (outageTimer === undefined) {
            outageTimer = window.setTimeout(() => {
              outageTimer = undefined
              if (stale()) return
              setConnection('disconnected')
              setError('与 Agent 的连接已中断，仍在自动重连。')
            }, 12_000)
          }
          void api.getTask(id).then((current) => {
            if (stale()) return
            setTask(current)
            if (live(current)) {
              settling = false
              return
            }
            // The connection may have dropped before the final events arrived.
            // Refresh the latest durable page before settling this task.
            void api.eventsPage(id, undefined).then((page) => {
              if (stale()) return
              discardPending()
              const latest = page.events
              const firstLatest = latest[0]?.seq
              setEvents((current) => {
                if (firstLatest === undefined) return latest
                const earlier = current.filter((ev) => ev.seq < firstLatest)
                return earlier.length > 0 ? [...earlier, ...latest] : latest
              })
              if (firstLatest === undefined || !hasMoreRef.current) {
                resetHistory(Boolean(page.has_more && page.oldest_seq != null), page.oldest_seq)
              }
              lastSeq.current = latest.at(-1)?.seq ?? lastSeq.current
              if (outageTimer !== undefined) window.clearTimeout(outageTimer)
              outageTimer = undefined
              stop()
              setConnection('idle')
              settled.current()
            }, () => {
              settling = false
              if (!stale()) setConnection('reconnecting')
            })
          }, () => {
            settling = false
            if (!stale()) setConnection('reconnecting')
          })
        },
      })
      close.current = () => {
        stop()
        discardPending()
        if (outageTimer !== undefined) window.clearTimeout(outageTimer)
        outageTimer = undefined
      }
    } catch (cause) {
      if (!stale()) {
        setConnection('disconnected')
        setError(cause instanceof Error ? cause.message : String(cause))
      }
    }
  }, [api])

  useEffect(() => {
    generation.current += 1
    const run = generation.current
    setTask(undefined)
    setEvents([])
    setError(undefined)
    setConnection('idle')
    resetHistory(false, null)
    lastSeq.current = -1
    if (taskId !== undefined) void load(taskId, run)
    return () => {
      generation.current += 1
      reading.current?.abort()
      reading.current = undefined
      close.current()
      close.current = () => {}
    }
  }, [taskId, load, resetHistory])

  const reload = useCallback(() => {
    if (taskId === undefined) return
    generation.current += 1
    void load(taskId, generation.current)
  }, [taskId, load])

  const history: HistoryPager = {
    more: hasMore,
    loading: pageState === 'loading',
    failed: pageState === 'failed',
    load: loadOlder,
  }

  return { task, events, connection, error, reload, history }
}
