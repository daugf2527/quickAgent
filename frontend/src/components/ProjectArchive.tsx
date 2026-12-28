import { useEffect, useState } from 'react'
import { projectArchive, type ArchiveData, type ArchiveFile, type ArchiveFact } from '../api.ts'
import type { OpenFilePreview } from '../filePreview.ts'
import css from './ProjectArchive.module.css'

const tabs = ['参数关联', '图纸版次', '全部资料', '待核'] as const
type Tab = typeof tabs[number]

export function ProjectArchive({ id, open, initialTab = '参数关联' }: { id: string; open: OpenFilePreview; initialTab?: Tab }) {
  const [data, setData] = useState<ArchiveData>()
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState('')
  const [folder, setFolder] = useState('')
  const [query, setQuery] = useState('')
  const [tab, setTab] = useState<Tab>(initialTab)
  const [limit, setLimit] = useState(40)
  const [scanned, setScanned] = useState(false)

  useEffect(() => {
    let alive = true
    projectArchive(id).then(value => {
      if (!alive) return
      setData(value)
      if (!value.archive.links.length) setTab('全部资料')
    }).catch((e: Error) => { if (alive) setError(e.message) })
      .finally(() => { if (alive) setBusy(false) })
    return () => { alive = false }
  }, [id])

  const scan = async () => {
    if (busy || !data) return
    setBusy(true)
    setError('')
    try {
      const next = await projectArchive(id, folder.trim())
      window.dispatchEvent(new Event('quickagent:archive-updated'))
      setData(next)
      setScanned(true)
      setTab(next.archive.links.length ? initialTab : '全部资料')
      setQuery('')
      setLimit(40)
    } catch (e) {
      setError(e instanceof Error ? e.message : '建档失败')
    } finally {
      setBusy(false)
    }
  }
  const all = data?.archive.files ?? []
  const drawings = all.filter(f => f.kind === '图纸')
  const issues = data?.archive.issues ?? []
  const links = data?.archive.links ?? []
  const counts = [links.length, drawings.length, all.length, issues.length]
  const has = (s: string) => s.toLowerCase().includes(query.trim().toLowerCase())
  const matchFile = (f: ArchiveFile) => [f.path, f.kind, f.number, f.revision].some(has)
  const fileRow = (file: ArchiveFile, fact?: ArchiveFact) => {
    const line = fact && /\.(md|txt)$/i.test(file.path) ? /^第 (\d+) 行$/.exec(fact.locator)?.[1] : undefined
    return <button type="button" className={css.file} onClick={() => open(file.path, line ? { line: Number(line) } : undefined)} title={'预览 ' + file.path}>
      <span className={css.label}>{file.kind} {file.number} {file.revision && file.revision + ' 版'}</span>
      <strong>{fact ? fact.value + ' ' + fact.unit : file.facts.length + ' 项参数'}</strong>
      <span className={css.path}>{file.path}{fact && ' · ' + fact.locator}</span>
      {fact && <span className={css.quote}>{fact.quote}</span>}
    </button>
  }
  const groups = links.filter(g => has(g.part) || has(g.name) || g.members.some(([i,j]) => matchFile(all[i]!) || has(all[i]!.facts[j]!.quote)))
  const filtered = (tab === '图纸版次' ? drawings : all).filter(f => matchFile(f) || f.facts.some(v => has(v.part) || has(v.name) || has(v.quote)))
  const notices = issues.filter(has)
  const total = tab === '待核' ? notices.length : tab === '参数关联' ? groups.length : filtered.length
  return <section className={css.panel} aria-label="工程资料建档">
    <div className={css.head}>
      <b>工程资料建档</b>
      <div className={css.root} title={data?.root}>{data?.root}</div>
      <form className={css.scan} onSubmit={e => { e.preventDefault(); void scan() }}>
        <input aria-label="项目内子目录" placeholder="整个项目" value={folder} disabled={busy} onChange={e => setFolder(e.target.value)} />
        <button type="submit" disabled={busy || !data}>{busy ? (data ? '扫描中…' : '读取中…') : folder.trim() ? '扫描子目录' : '扫描项目'}</button>
      </form>
      {error && <div role="alert" className={css.warn}>{error}</div>}
      {(all.length > 0 || issues.length > 0) && <>
        <nav aria-label="资料分类">{tabs.map((t, i) => <button type="button" key={t} aria-pressed={t === tab} onClick={() => { setTab(t); setLimit(40); setQuery('') }}>{t} {counts[i]}</button>)}</nav>
        <input type="search" placeholder="搜索图号、部位、参数或文件" aria-label="搜索工程资料" value={query} onChange={e => { setQuery(e.target.value); setLimit(40) }} />
      </>}
    </div>
    <div className={css.results} aria-busy={busy}>
      {!busy && data && total === 0 && <p>{all.length || issues.length ? '没有匹配的记录' : scanned ? '目录中未找到资料' : '当前项目尚未建档'}</p>}
      {tab === '参数关联' ? groups.slice(0, limit).map(g => <article key={JSON.stringify([g.part,g.name])}>
        <div className={css.group}><b>{g.part} · {g.name}</b><span className={g.mismatch ? css.warn : css.label}>{g.mismatch ? '取值或单位不同' : '待核实'}</span></div>
        {g.members.map(([i,j]) => <div key={i + ':' + j}>{fileRow(all[i]!,all[i]!.facts[j]!)}</div>)}
      </article>) : tab === '待核' ? notices.slice(0,limit).map((s,i) => <article className={css.warn} key={i}>{s}</article>) :
        filtered.slice(0,limit).map(f => <article key={f.path}>{fileRow(f)}
          {f.duplicate && <div className={css.path}>内容相同 · {f.duplicate}</div>}
          {f.warnings.map((w,i) => <div key={i} className={css.warn}>{w}</div>)}
          {f.facts.length > 0 && <details><summary>参数摘录</summary>{f.facts.map((v,i) => <p key={i}>{v.locator} · {v.quote}</p>)}</details>}
        </article>)}
      {total > limit && <button type="button" onClick={() => setLimit(limit + 40)}>显示更多</button>}
    </div>
  </section>
}
