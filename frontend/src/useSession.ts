import { useCallback, useEffect, useRef, useState } from 'react'
import { type AgentEvent, type Task } from './api.ts'
import { useAgentApi } from './host/runtime.tsx'

export type Connection = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected'

export interface Session {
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
  const close = useRef<() => void>(() => {})
  const settled = useRef(onSettled)
  settled.current = onSettled

  const load = useCallback(async (id: string, run: number) => {
    const stale = () => run !== generation.current
    close.current()
    close.current = () => {}
    try {
      const [nextTask, history] = await Promise.all([api.getTask(id), api.events(id)])
      if (stale()) return
      setTask(nextTask)
      setError(undefined)
      setEvents(history)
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
            // Prefer incremental cursor sync (`after_seq`) to avoid re-fetching full long histories.
            const fetchDelta = typeof api.eventsAfter === 'function' && lastSeq.current >= 0
              ? api.eventsAfter(id, lastSeq.current)
              : api.events(id).then(events => ({ events, reset: true as const }))
            void fetchDelta.then((page) => {
              if (stale()) return
              discardPending()
              if (page.reset) {
                setEvents(page.events)
                lastSeq.current = page.events.at(-1)?.seq ?? -1
              } else if (page.events.length > 0) {
                const fresh = page.events.filter(event => event.seq > lastSeq.current)
                if (fresh.length > 0) {
                  setEvents(current => [...current, ...fresh])
                  lastSeq.current = fresh.at(-1)?.seq ?? lastSeq.current
                }
              }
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
    lastSeq.current = -1
    if (taskId !== undefined) void load(taskId, run)
    return () => {
      generation.current += 1
      close.current()
      close.current = () => {}
    }
  }, [taskId, load])

  const reload = useCallback(() => {
    if (taskId === undefined) return
    generation.current += 1
    void load(taskId, generation.current)
  }, [taskId, load])

  return { task, events, connection, error, reload }
}
