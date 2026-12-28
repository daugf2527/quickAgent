import { useEffect, useState } from 'react'
import { api } from '../api.ts'

interface Result {
  ok?: boolean
  text_matches?: { snippet?: string; content?: string; doc_name?: string; doc_id?: string }[]
  block_auto_signoff?: boolean
  verification_incomplete?: boolean
}

export function RecheckEvidence({ raw }: { raw: string }) {
  const [result, setResult] = useState<Result>()
  const [error, setError] = useState('')
  const [retry, setRetry] = useState(0)
  const [pending, setPending] = useState(true)
  const query = JSON.parse(raw)
  useEffect(() => {
    let active = true
    let timer: number
    let attempts = 0
    async function check() {
      try {
        const data = await api.skillTool<Result>('eng-14ju', '检索知识库', JSON.parse(raw))
        if (!active) return
        if (data.ok !== true || !Array.isArray(data.text_matches)) throw new Error('未返回检索结果')
        setResult(data)
        setError('')
        setPending(false)
      } catch (e) {
        if (!active) return
        const reason = String(e)
        setError(reason)
        if (++attempts < 4 && /connect|timed? ?out|timeout|502|503|504|408/i.test(reason)
          && !/denied|401|403|forbidden/i.test(reason)) {
          timer = window.setTimeout(() => void check(), 15000 * attempts)
        } else setPending(false)
      }
    }
    setPending(true)
    timer = window.setTimeout(() => void check(), retry ? 0 : 15000)
    return () => { active = false; clearTimeout(timer) }
  }, [raw, retry])
  const matches = result?.text_matches ?? []
  return <div role="status">
    “{String(query.message).slice(0, 60)}” · {pending ? '正在自动补查原查询' : result
      ? matches.length ? '已补查，请核对原文后再确认结论。' : '补查未找到对应条文，请补充依据。'
      : '补查未完成，请检查知识库连接。'}
    {!pending && !result && <button type="button" onClick={() => setRetry(v => v + 1)}>重新补查</button>}
    {error && <details><summary>补查诊断</summary>{error.slice(0, 300)}</details>}
    {matches.length > 0 && <details><summary>查看补查资料（{matches.length}）</summary>
      {matches.map((hit, i) => <p key={i}>{hit.doc_name || hit.doc_id} · {hit.snippet || hit.content}</p>)}
    </details>}
  </div>
}
