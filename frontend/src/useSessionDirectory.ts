import { useCallback, useEffect, useRef, useState } from 'react'
import { api, type Task } from './api.ts'

export function useSessionDirectory(query: string, workspace = '', plugins = '') {
  const [tasks, setTasks] = useState<Task[]>([])
  const [more, setMore] = useState(true)
  const [status, setStatus] = useState<'loading' | 'ready' | 'error'>('loading')
  const next = useRef(0)
  const request = useRef<AbortController>()
  const q = query.trim()
  const load = useCallback(() => {
    if (request.current) return
    const controller = new AbortController()
    request.current = controller
    const offset = next.current
    setStatus('loading')
    void api.sidebarTasks({
      mode: 'directory', dock: workspace ? 'workspace' : 'all', workspace, q, plugins, limit: 40, offset,
    }, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])).then(page => {
      if (controller.signal.aborted) return
      next.current += page.tasks.length
      setTasks(old => [...new Map([...old, ...page.tasks].map(t => [t.task_id, t])).values()])
      setMore(page.more && page.tasks.length > 0)
      setStatus('ready')
    }).catch(() => { if (!controller.signal.aborted) setStatus('error') })
      .finally(() => { if (request.current === controller) request.current = undefined })
  }, [q, workspace, plugins])
  useEffect(() => {
    next.current = 0
    setTasks([])
    setMore(true)
    setStatus('loading')
    const timer = setTimeout(load, q ? 220 : 0)
    return () => {
      clearTimeout(timer)
      request.current?.abort()
      request.current = undefined
    }
  }, [load])
  return { tasks, more, status, load }
}
