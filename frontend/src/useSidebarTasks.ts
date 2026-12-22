import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { Task } from './api.ts'
import { useAgentApi } from './host/runtime.tsx'

type Mode = 'chat' | 'code'
const running = (task: Task) => task.status === 'running' || task.status === 'cancelling'

export function useSidebarTasks(mode: Mode, taskId: string | undefined, defer = false) {
  const api = useAgentApi()
  const [query, setQuery] = useState('')
  const [archived, setArchived] = useState(false)
  const [rows, setRows] = useState<readonly Task[]>([])
  const [extra, setExtra] = useState<readonly Task[]>([])
  const [matches, setMatches] = useState<ReadonlyMap<string, string>>(new Map())
  const [more, setMore] = useState(false)
  const [loading, setLoading] = useState(false)
  const [failed, setFailed] = useState(false)
  const watch = useRef<string[]>([])
  const selected = useRef(taskId)
  selected.current = taskId
  const request = useRef<(append: boolean) => void>(() => {})
  const refresh = useCallback(() => request.current(false), [])
  const loadMore = useCallback(() => request.current(true), [])
  const remove = useCallback((ids: readonly string[]) => {
    setRows(old => old.filter(t => !ids.includes(t.task_id)))
    setExtra(old => old.filter(t => !ids.includes(t.task_id)))
  }, [])
  const q = query.trim()
  useEffect(() => {
    if (defer) return
    let controller: AbortController | undefined
    let pending = false
    let nextOffset = 0
    let signature = ''
    let timer: number
    const schedule = () => {
      window.clearTimeout(timer)
      if (q || (document.hidden && !watch.current.length)) return
      timer = window.setTimeout(() => void fetchPage(false, true), watch.current.length ? 10000 : 60000)
    }
    async function fetchPage(append: boolean, automatic = false) {
      if (controller) {
        if (!append && !automatic) pending = true
        return
      }
      window.clearTimeout(timer)
      controller = new AbortController()
      const {signal} = controller
      if (!automatic) setLoading(true)
      try {
        const ids = selected.current ? [...watch.current, selected.current] : watch.current
        const offset = append ? nextOffset : 0
        const page = typeof api.sidebarTasks === 'function'
          ? await api.sidebarTasks({ mode, offset, archived, q, watch: ids.join(',') },
              AbortSignal.any([signal, AbortSignal.timeout(20000)]))
          : {tasks: await api.listTasks(24), more:false, matches:[], extra:[]}
        if (signal.aborted) return
        setFailed(false)
        if (append) {
          nextOffset += page.tasks.length
          setRows(previous => [...new Map([...previous, ...page.tasks].map(t => [t.task_id,t])).values()])
          setMore(page.more)
        } else {
          if (!q) {
            watch.current = [...page.tasks, ...page.extra].filter(running).map(t => t.task_id)
            setExtra(old => JSON.stringify(old) === JSON.stringify(page.extra) ? old : page.extra)
          }
          const next = JSON.stringify([page.tasks, page.more, page.matches])
          if (!automatic || signature !== next) {
            signature = next
            nextOffset = page.tasks.length
            setRows(page.tasks)
            setMore(page.more)
            setMatches(new Map(page.matches.map(m => [m.task_id, m.snippet])))
          }
        }
      } catch {
        if (!signal.aborted) setFailed(true)
      } finally {
        if (!signal.aborted) {
          controller = undefined
          setLoading(false)
          if (pending) { pending = false; void fetchPage(false) }
          else schedule()
        }
      }
    }
    request.current = append => { void fetchPage(append) }
    const resume = () => {
      if (document.hidden) schedule()
      else if (!q) void fetchPage(false, true)
    }
    setRows([])
    setMore(false)
    setFailed(false)
    setLoading(true)
    setMatches(new Map())
    timer = window.setTimeout(() => void fetchPage(false), q ? 250 : 0)
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', resume)
    return () => {
      controller?.abort()
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('online', resume)
    }
  }, [api, mode, archived, q, defer])
  const allTasks = useMemo(() => [...new Map([...extra, ...rows].map(t => [t.task_id,t])).values()], [extra, rows])
  return {allTasks, rows, refresh, remove, sidebar: {
    query, setQuery, archived, setArchived, matches, more, loading: defer || loading, failed, loadMore, refresh,
  }}
}
