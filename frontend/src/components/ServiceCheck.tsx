import { useEffect, useRef, useState } from 'react'
import { api, type SettingsData } from '../api.ts'
import css from './ServiceCheck.module.css'

const required = ['企业工法库', '施工图纸库', '现行规范库', '红线安全库', '计算模板库']
const impacts = {
  model: '对话模型待确认，请检查模型设置或切换模型。',
  rag: '规范和引用依据待核实，正在自动重连。',
  word: 'Word 预览受限，请检查办公插件。',
  'cad-viewer': '图纸预览或解析受限，请检查 CAD 插件。',
  'shield-review': '方案审稿受限，请检查审稿插件。',
  'eng-14ju': '工程核查受限，请检查工程插件。',
}
type Id = keyof typeof impacts
type Check = { id: Id; detail: string; failed: boolean }
type Props = { muted?: boolean; settings: SettingsData | undefined; model: string | undefined; provider: string | undefined }
const plugins = ['word', 'cad-viewer', 'shield-review', 'eng-14ju'] as const

async function probe(id: Id, run: () => Promise<string>): Promise<Check> {
  let timer: number | undefined
  try {
    const detail = await Promise.race([run(), new Promise<never>((_, reject) => {
      timer = window.setTimeout(() => reject(new Error('检查超时')), 22000)
    })])
    return { id, detail, failed: false }
  } catch (error) {
    return { id, detail: String(error).slice(0, 300), failed: true }
  } finally {
    clearTimeout(timer)
  }
}

async function knowledge(verifySearch: boolean, signal: AbortSignal) {
  const result = await api.skillTool<{ ok: boolean; data: { libraries: { libraries: string[] } } }>(
    'eng-14ju', '检索知识库', { action: 'libraries' }, signal)
  const names = result.data?.libraries?.libraries
  if (!result.ok || !Array.isArray(names)) throw new Error('知识库未返回目录')
  const missing = required.filter(name => !names.includes(name))
  if (missing.length) throw new Error('未连接到' + missing.join('、'))
  if (verifySearch) {
    const sample = await api.skillTool<{ ok: boolean; text_matches?: unknown[] }>('eng-14ju', '检索知识库', {
      message: '施工安全', selected_libraries: ['现行规范库'], text_top_k: 1, image_top_k: 1,
    }, signal)
    if (!sample.ok || !sample.text_matches?.length) throw new Error('现行规范库未返回自检条文')
  }
  return required.join('、')
}

const probes = new Map<string, { until: number; result: Promise<Check[]> }>()
function sharedChecks(key: string, force: boolean, check: () => Promise<Check[]>) {
  const hit = probes.get(key)
  if (hit && (!force || hit.until === Infinity) && hit.until > Date.now()) return hit.result
  const entry = { until: Infinity, result: check() }
  probes.set(key, entry)
  void entry.result.then(checks => {
    entry.until = Date.now() + (checks.some(c => c.failed) ? 12_000 : 60_000)
  }, () => { if (probes.get(key) === entry) probes.delete(key) })
  for (const [name, item] of probes) if (item.until <= Date.now() || probes.size > 12) probes.delete(name)
  return entry.result
}

export function ServiceCheck({ settings, model, provider, muted }: Props) {
  const [revision, refresh] = useState(0)
  const forceNext = useRef(false)
  const [results, setResults] = useState<Check[]>([])
  const [checking, setChecking] = useState(true)
  const [restored, setRestored] = useState(false)
  const [open, setOpen] = useState(false)
  const route = settings?.providers.find(item => item.id === provider)
  const url = route?.url
  const apiType = route?.api_type
  const configured = !!model && route?.models.includes(model)
  useEffect(() => {
    if (muted || settings === undefined) return
    let stopped = false
    let timer: number | undefined
    let previousFailure = false
    setChecking(true)
    setRestored(false)
    setResults([])
    async function run(onlyKnowledge: boolean) {
      const force = forceNext.current
      forceNext.current = false
      const key = JSON.stringify([provider, model, url, apiType, configured, settings?.revision, onlyKnowledge, previousFailure])
      const checks = await sharedChecks(key, force, async () => {
        // Do not tie a per-instance AbortController to the shared module-level probe cache:
        // navigating away while a probe is in flight would abort sibling callers and poison
        // the cache with a fake 12s AbortError failure.
        const signal = AbortSignal.timeout(22000)
        const tasks = [probe('rag', () => knowledge(!onlyKnowledge || previousFailure, signal))]
        if (!onlyKnowledge) {
          tasks.push(probe('model', async () => {
            if (!provider || !url || !configured || !model) throw new Error('当前模型未配置')
            const list = await api.discoverModels({ id: provider, url, ...(apiType ? { api_type: apiType } : {}) }, signal)
            if (!list.models.includes(model)) throw new Error('上游目录未列出 ' + model)
            return '模型目录已确认 ' + model + '（未发送对话）'
          }))
          const packages = api.healthPackages()
          for (const id of plugins) tasks.push(probe(id, async () => {
            const entry = (await packages).packages.find(item => item.id === id)
            if (!entry?.enabled || entry.scope == null) throw new Error('插件未启用')
            if (id === 'eng-14ju') {
              for (const name of ['工程核查', '检索知识库', '查询知识图谱']) {
                if (!entry.tools.includes(name)) throw new Error('缺少' + name)
              }
              return '工程核查和检索工具已挂载'
            }
            const response = await fetch('/agent/skill-packages/' + id + '/local-api/api/health', {
              cache: 'no-store', signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
            })
            if (!response.ok) throw new Error('HTTP ' + response.status)
            const data = await response.json()
            if (data.ok !== true || (id === 'cad-viewer' && data.cadpeek_available !== true)
              || (id === 'shield-review' && data.shield_script_available !== true)) throw new Error('服务或解析程序不可用')
            return '服务检查通过'
          }))
        }
        return Promise.all(tasks)
      })
      if (stopped) return
      setResults(old => onlyKnowledge ? [...checks, ...old.filter(c => c.id !== 'rag')] : checks)
      setChecking(false)
      const failed = checks.some(c => c.id === 'rag' && c.failed)
      setRestored(previousFailure && !failed)
      previousFailure = failed
      const retryAll = checks.some(c => c.id !== 'rag' && c.failed)
      timer = window.setTimeout(() => { void run(!retryAll) }, failed || retryAll ? 15000 : 90000)
    }
    timer = window.setTimeout(() => { void run(false) }, 250)
    return () => { stopped = true; clearTimeout(timer) }
  }, [provider, model, url, apiType, configured, settings?.revision, settings !== undefined, revision, muted])
  const failed = results.filter(c => c.failed)
  if (muted || (!failed.length && !open)) return null
  const summary = failed.length > 1
    ? '有 ' + failed.length + ' 项服务暂时无法确认，正在自动重试。'
    : failed[0] ? impacts[failed[0].id] : restored ? '知识库已重连' : '服务检查通过'
  return <div className={css.check} data-service-check data-warning={failed.length > 0}>
    <div className={css.row}>
      <span role="status">{checking ? '正在重新检查服务…' : summary}</span>
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? '收起诊断' : '诊断详情'}</button>
      <button type="button" disabled={checking} onClick={() => { forceNext.current = true; refresh(v => v + 1) }}>重新检查</button>
    </div>
    {open && <div className={css.list}>{results.map(c => <div key={c.id}>
      <strong>{c.id}</strong> · {c.failed && impacts[c.id]}{c.detail}
    </div>)}</div>}
  </div>
}
