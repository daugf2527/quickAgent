import { useEffect, useState } from 'react'
import type { parseGfmWithMath } from './parse.ts'

type Result = { markdown: ReturnType<typeof parseGfmWithMath>; code: string | undefined }
type Kind = keyof Result
let worker: Worker | undefined
let serial = 0
const pending = new Map<number, (data: { value?: unknown; failed?: boolean }) => void>()

function background() {
  if (!worker) {
    const current = new Worker(new URL('./markup.worker.ts', import.meta.url), { type: 'module' })
    current.onmessage = ({data}) => pending.get(data.id)?.(data)
    current.onmessageerror = current.onerror = () => {
      if (worker !== current) return
      current.terminate()
      worker = undefined
      for (const finish of pending.values()) finish({ failed: true })
    }
    worker = current
  }
  return worker
}

export function useMarkupWorker<K extends Kind>(kind: K, enabled: boolean, text: string, lang?: string) {
  const [reply, setReply] = useState<{text: string; lang: string | undefined; value: Result[K]; failed: boolean}>()
  useEffect(() => {
    if (!enabled) return
    const id = ++serial
    const finish = (data: { value?: unknown; failed?: boolean }) => {
      if (!pending.delete(id)) return
      clearTimeout(deadline)
      setReply({text, lang, value: data.value as Result[K], failed: !!data.failed})
    }
    const deadline = setTimeout(() => finish({ failed: true }), 15000)
    pending.set(id, finish)
    try { background().postMessage({ id, kind, text, lang }) }
    catch { finish({ failed: true }) }
    return () => { clearTimeout(deadline); pending.delete(id) }
  }, [kind, enabled, text, lang])
  return enabled && reply?.text === text && reply.lang === lang ? reply : undefined
}
