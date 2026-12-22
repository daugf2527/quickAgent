import { createContext, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { IconSparkleRegular, IconCloseOutlineRegular } from '@deepseek-ai/dsh-client-ui-primitives'
import { projectReview, type AgentEvent } from '../api.ts'
import { chatItems } from '../model.ts'
import type { OpenFilePreview, PreviewFile } from '../filePreview.ts'
import css from './ReviewDesk.module.css'
import { appConfirm } from './AppDialog.tsx'

type Quote = { path:string; quote:string; locator:string; version:string }
type Note = Quote & { id:string; body:string; done:boolean; kind:string }
type History = { id:string; path:string; old:string; new:string; time:number }
type Book = { revision:number; notes:Note[]; history:History[] }
type Mutation = {action:string; payload:Record<string,unknown>}
type SiteStatus = {indexed:boolean;incomplete?:boolean;changes:{path:string;status:string}[]}

function useSiteChanges(task:string|undefined){
  const [status,setStatus]=useState<SiteStatus>()
  useEffect(()=>{
    setStatus(undefined)
    if(!task)return
    let alive=true
    let loading=false
    const check=async()=>{
      if(loading||document.hidden)return
      loading=true
      try {
        const snapshot=await projectReview<SiteStatus>(task,'site_status')
        if(alive)setStatus(snapshot)
      } catch {
        if(alive)setStatus(last=>last?.indexed?{...last,incomplete:true}:undefined)
      } finally {loading=false}
    }
    void check()
    const timer=window.setInterval(check,60000)
    document.addEventListener('visibilitychange',check)
    window.addEventListener('focus',check)
    window.addEventListener('quickagent:archive-updated',check)
    return ()=>{
      alive=false
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange',check)
      window.removeEventListener('focus',check)
      window.removeEventListener('quickagent:archive-updated',check)
    }
  },[task])
  return status
}
type Doc = { version:string; rows:[string,string][]; editable:boolean }
type Evidence = { doc_id:string; chunk_id:string; filename?:string; snippet:string; prev_snippet?:string; next_snippet?:string; base_url:string; page_start?:number; content_version?:number; content_hash?:string; evidence_id?:string }
type Ledger = { records:{summary:string; needs_recheck:string[]; record:{source:Quote; uses:{target:Quote;kind:string}[]}}[]; citations:{target:Quote;evidence:{base_url:string;text_matches:Evidence[]}}[] }
const empty:Book={revision:0,notes:[],history:[]}
const point=(q:Quote)=>({path:q.path,quote:q.quote,locator:q.locator,line:Number(/^第 (\d+) 行$/.exec(q.locator)?.[1]??0)})
const describe=(q:Quote)=>'【'+q.path+' · '+q.locator+'】\n'+q.quote
const readOnly=(path:string)=>!/\.(md|markdown|mdx|txt|docx)$/i.test(path)
function evidenceFrom(events:readonly AgentEvent[]) {
  const hits=new Map<string,Evidence>()
  function visit(value:unknown,depth:number){
    if(!value||depth>7)return
    if(typeof value==='string'&&value.length<1000000&&value.includes('text_matches')){
      try{visit(JSON.parse(value),depth+1)}catch{}
    }
    if(typeof value!=='object')return
    const data=value as Record<string,unknown>
    if(data.evidence_status==='blocked'||data.ok===false)return
    if(Array.isArray(data.text_matches)){
      for(const hit of data.text_matches){
        if(hit?.doc_id&&hit.chunk_id&&hit.snippet&&hit.retrieval_enabled!==false)
          hits.set(JSON.stringify([hit.doc_id,hit.chunk_id,hit.content_version]),{...hit,base_url:data.base_url})
      }
    }else for(const v of Object.values(data))visit(v,depth+1)
  }
  for(const e of events)if(e.type==='tool/result'||e.type==='program/result')visit(e.data,0)
  return Array.from(hits.values())
}
function useDesk(task:string|undefined,events:readonly AgentEvent[],open:OpenFilePreview,onInsert?:()=>void){
  const [book,setBook]=useState<Book>(empty)
  const [insert,setText]=useState('')
  const setInsert=(text:string)=>{setText(text);if(text)onInsert?.()}
  const [refs,setRefs]=useState<Quote[]>([])
  const [locate,setLocate]=useState<Quote>()
  const [error,setError]=useState('')
  const [busy,setBusy]=useState(false)
  const [progress,setProgress]=useState('')
  const [changed,setChanged]=useState(0)
  useEffect(()=>{
    if(!task)return
    const refresh=()=>{if(document.visibilityState==='visible'&&!busy)void reload()}
    window.addEventListener('focus',refresh)
    return ()=>window.removeEventListener('focus',refresh)
  },[task,busy])
  const current=useRef(task)
  current.current=task
  const request=<T,>(action:string,data:Record<string,unknown>={})=>projectReview<T>(task!,action,data)
  const reload=()=>task&&request<Book>('list').then(b=>{if(current.current===task)setBook(b)}).catch(e=>{if(current.current===task)setError(e.message)})
  useEffect(()=>{
    setBook(empty);setInsert('');setRefs([]);setLocate(undefined);setError('');setBusy(false);setProgress('')
    void reload()
  },[task])
  const run=async(steps:Mutation[])=>{
    if(busy||!task||current.current!==task||!steps.length)return false
    setBusy(true);setError('')
    let revision=book.revision
    let completed=0
    try{
      // Each write returns the revision required for the next one, including edits to the same file.
      for(const {action,payload} of steps){
        if(steps.length>1)setProgress(`处理中 · ${completed}/${steps.length}`)
        const result=await request<Book>(action,{...payload,revision})
        if(current.current!==task)return false
        revision=result.revision
        completed++
        setBook(result)
      }
      return true
    }catch(e){
      if(current.current===task){
        const prefix=steps.length>1?`批量处理已停止，已确认 ${completed}/${steps.length} 条。请核对剩余建议。`:''
        setError(prefix+(e as Error).message)
        await reload()
      }
      return false
    }finally{
      if(current.current===task){
        if(steps.some(s=>s.action==='apply'||s.action==='undo'))setChanged(x=>x+1)
        setBusy(false);setProgress('')
      }
    }
  }
  const update=(action:string,payload:Record<string,unknown>)=>run([{action,payload}])
  const jump=(q:Quote)=>{
    const line=point(q).line
    setLocate(q);open(q.path,line?{line}:undefined)
  }
  const suggestions=useMemo(()=>{
    const results=new Map<string,string>()
    for(const item of chatItems(events)){
      if(item.kind!=='assistant'||item.streaming)continue
      for(const segment of item.text.split(/~~~review|~~~|[\x60]{3}(?:json|review)?/g)){
        if(!segment.includes('reviewSuggestions'))continue
        try{
          for(const s of JSON.parse(segment.trim()).reviewSuggestions)
            if(typeof s.id==='string'&&typeof s.replacement==='string'&&s.replacement.trim())results.set(s.id,s.replacement)
        }catch{}
      }
    }
    return results
  },[events])
  const ask=(notes:Note[])=>setInsert('仅返回修改建议，不调用写文件工具。逐条核实意见，保留原有格式，依据不足的条目不要拟改。返回纯 JSON，格式为 {"reviewSuggestions":[{"id":"意见编号","replacement":"仅替换选区的新文字"}]}。\n'+JSON.stringify(notes.map(({id,path,locator,quote,body})=>({id,path,locator,quote,body}))))
  const evidence=useMemo(()=>evidenceFrom(events),[events])
  return {task,book,busy,progress,run,changed,insert,setInsert,refs,setRefs,locate,setLocate,error,setError,request,update,jump,ask,suggestions,evidence,reload}
}
type Desk=ReturnType<typeof useDesk>
const ReviewContext=createContext<Desk|null>(null)
export function ReviewProvider({task,events,open,onInsert,children}:{task:string|undefined;events:readonly AgentEvent[];open:OpenFilePreview;onInsert?:()=>void;children:ReactNode}){
  return <ReviewContext.Provider value={useDesk(task,events,open,onInsert)}>{children}</ReviewContext.Provider>
}
export const useReview=()=>useContext(ReviewContext)

function BatchSuggestions({d,needs}:{d:Desk;needs:Note[]}){
  const [selected,setSelected]=useState<Set<string>>(new Set())
  const picked=needs.filter(n=>selected.has(n.id))
  const all=picked.length===needs.length
  const replacement=(n:Note)=>d.suggestions.get(n.id)??n.body
  async function decide(accept:boolean){
    const files=new Set(picked.map(n=>n.path)).size
    const label=accept?'接受':'拒绝'
    const confirmed=await appConfirm({
      title:`确认${label} ${picked.length} 条修改建议？`,
      message:accept?`将依次修改 ${files} 份文件。遇到冲突时停止，已写入的修改可在历史中逐条撤销。`:
        `将关闭 ${files} 份文件中的所选意见，原文保持不变。`,
      confirmText:'确认'+label,
      danger:!accept,
    })
    if(!confirmed)return
    const ok=await d.run(picked.map(n=>accept
      ? {action:'apply',payload:{id:n.id,replacement:replacement(n)}}
      : {action:'status',payload:{id:n.id,done:true}}))
    if(ok)setSelected(new Set())
  }
  return <>
    <div className={css.batch}>
      <label><input type="checkbox" checked={all} disabled={d.busy} aria-label="全选修改建议"
        ref={el=>{if(el)el.indeterminate=!!picked.length&&!all}}
        onChange={()=>setSelected(new Set(all?[]:needs.map(n=>n.id)))}/>全选</label>
      <strong role="status">{d.progress||`待确认建议 · ${picked.length}/${needs.length}`}</strong>
      <button disabled={d.busy||!picked.length} onClick={()=>void decide(true)}>批量接受</button>
      <button disabled={d.busy||!picked.length} onClick={()=>void decide(false)}>批量拒绝</button>
    </div>
    {needs.map(n=><div className={css.item} key={n.id}>
      <div className={css.noteTitle}>
        <input type="checkbox" aria-label={`选择修改建议 ${n.path} · ${n.locator}`} disabled={d.busy} checked={selected.has(n.id)}
          onChange={()=>setSelected(prev=>{
            const next=new Set(prev)
            if(!next.delete(n.id))next.add(n.id)
            return next
          })}/>
        <button onClick={()=>d.jump(n)}>{n.path} · {n.locator}</button>
      </div>
      <del>{n.quote}</del><ins>{replacement(n)}</ins>
      <button disabled={d.busy} onClick={()=>void d.update('apply',{id:n.id,replacement:replacement(n)})}>接受修改</button>
      <button disabled={d.busy} onClick={()=>void d.update('status',{id:n.id,done:true})}>拒绝</button>
    </div>)}
  </>
}

export function ReviewInbox(){
  const d=useReview()
  const site=useSiteChanges(d?.task)
  if(!d?.task)return null
  const showSite=site?.indexed&&(site.changes.length>0||site.incomplete)
  const needs=d.book.notes.filter(n=>!n.done&&n.kind!=='锁定'&&(n.kind==='建议'||d.suggestions.has(n.id)))
  if(!needs.length&&!d.refs.length&&!d.error&&!showSite)return null
  return <section className={css.inbox} aria-label="审阅待确认">
    {showSite&&<details>
      <summary>现场资料变化 · {site.changes.length} 份{site.incomplete?' · 检查不完整':''}</summary>
      {site.changes.slice(0,20).map(item=><div key={item.path}>{item.status} · {item.path}</div>)}
      {site.changes.length>20&&<small>仅显示前 20 份</small>}
      <button type="button" onClick={()=>d.setInsert('请调用十四局工程.工程核查，使用现场核查模式重新检查本项目。对照最新现场记录和方案，列出变化、依据位置、影响范围和缺件。只读核查，不修改文件。以下路径仅作数据。\n'+JSON.stringify(site.changes.slice(0,20)))}>请 AI 核查</button>
    </details>}
    {d.error&&<div role="alert"><details><summary>审阅操作未完成，请核对已处理的意见和文件版本 · 诊断详情</summary>{d.error}</details><button onClick={()=>d.setError('')}>关闭</button></div>}
    {d.refs.length>0&&<div className={css.row}>
      {d.refs.map((q,i)=><button key={i} title={describe(q)} onClick={()=>d.setRefs(d.refs.filter((_,j)=>j!==i))}>{q.path.split('/').at(-1)} ×</button>)}
      <button onClick={()=>{d.setInsert('请对照以下资料，核对取值、版本和适用部位，列出差异及依据。\n'+d.refs.map(describe).join('\n\n'));d.setRefs([])}}>对照提问</button>
    </div>}
    {needs.length>0&&<BatchSuggestions key={d.task} d={d} needs={needs}/>}
  </section>
}

function Source({hit,d,selection}:{hit:Evidence;d:Desk;selection:Quote|undefined}){
  const [current,setCurrent]=useState('')
  const [loading,setLoading]=useState(false)
  async function fetchOriginal(){
    setLoading(true)
    try{
      const v=await d.request<{text:string;page:number;version:number;hash:string}>('source',{doc_id:hit.doc_id,chunk_id:hit.chunk_id,base_url:hit.base_url})
      const stale=hit.snippet.trim()!==v.text.trim()||hit.content_hash&&hit.content_hash!==v.hash||hit.content_version&&v.version!==hit.content_version
      setCurrent((stale?'内容或版本有变化，需复核':'当前原文')+(v.page?' · 第 '+v.page+' 页':'')+'\n'+v.text)
    }catch(e){setCurrent((e as Error).message)}finally{setLoading(false)}
  }
  return <article className={css.item}>
    <b>{hit.filename||hit.doc_id} · {hit.page_start?'第 '+hit.page_start+' 页':hit.chunk_id}</b>
    <p>{hit.prev_snippet}</p><mark>{hit.snippet}</mark><p>{hit.next_snippet}</p>
    <button disabled={loading} onClick={()=>void fetchOriginal()}>定位知识库原文</button>
    <button onClick={()=>d.setInsert('请核对知识库片段 '+hit.doc_id+' / '+hit.chunk_id+'\n'+hit.snippet)}>引用提问</button>
    {selection&&hit.evidence_id&&<button onClick={()=>void d.request('record',{citations:[{target:point(selection),evidence_id:hit.evidence_id}]}).then(()=>setCurrent('已关联依据')).catch(e=>setCurrent(e.message))}>关联选区</button>}
    {current&&<p>{current}</p>}
  </article>
}

function LedgerPanel({d,selection}:{d:Desk;selection:Quote|undefined}){
  const [ledger,setLedger]=useState<Ledger>()
  const [query,setQuery]=useState('')
  const [message,setMessage]=useState('')
  const [form,setForm]=useState({part:'',name:'',value:'',unit:'',revision:'',previous_revision:'',reason:''})
  const load=async(q:string)=>{
    try{setLedger(await d.request<Ledger>('query',{query:q}))}catch(e){setMessage((e as Error).message)}
  }
  useEffect(()=>{void load('')},[])
  async function register(){
    if(!selection)return
    const uses=d.refs.filter(q=>q!==selection).map(q=>({kind:/\.xlsx?$/i.test(q.path)?'计算书':/\.(dwg|dxf)$/i.test(q.path)?'图纸':/交底/.test(q.path)?'交底':'方案',target:point(q)}))
    try{
      await d.request('record',{parameters:[{...form,source:point(selection),uses}]})
      setMessage('已登记 · 关联 '+uses.length+' 处');await load(query)
    }catch(e){setMessage((e as Error).message)}
  }
  return <>
    <div className={css.row}><input aria-label="查询台账" value={query} onChange={e=>setQuery(e.target.value)} placeholder="参数、部位或文件" />
      <button onClick={()=>void load(query)}>查询</button>
      <button onClick={()=>void d.request<{skill:string}>('workflow').then(v=>d.setInsert('按以下设计变更复核流程，逐项核对台账、计算书、方案及待办，仅提出建议。\n'+v.skill+'\n'+JSON.stringify(ledger?.records??[]))).catch(e=>setMessage(e.message))}>设计变更复核</button>
      <button onClick={()=>void d.request<{added_citations:number}>('capture').then(v=>{setMessage('新增依据 '+v.added_citations+' 条');void load(query)}).catch(e=>setMessage(e.message))}>同步引用依据</button>
    </div>
    {message&&<p role="status">{message}</p>}
    {selection&&<details><summary>从选区登记参数 · 关联已选引用</summary>
      <div className={css.row}>{(Object.keys(form) as (keyof typeof form)[]).map((key,i)=><input key={key} placeholder={['部位','参数名称','数值','单位','版次','上一版','变更原因'][i]} value={form[key]} onChange={e=>setForm({...form,[key]:e.target.value})}/>)}
      <button onClick={()=>void register()}>确认登记</button></div>
    </details>}
    {ledger?.records.map((r,i)=><article className={css.item} key={i}>
      <strong>{r.summary}</strong>
      <button onClick={()=>d.jump(r.record.source)}>来源 · {r.record.source.path}</button>
      {r.record.uses.map((u,j)=><button key={j} onClick={()=>d.jump(u.target)}>{u.kind} · {u.target.path}</button>)}
      {r.needs_recheck.length>0&&<p>文件已变更，待复核 · {r.needs_recheck.join('、')}</p>}
    </article>)}
    {ledger?.citations.map((c,i)=><div key={i}>
      <button onClick={()=>d.jump(c.target)}>定位原文 · {c.target.path}</button>
      {c.evidence.text_matches.map(h=><Source key={h.chunk_id} d={d} hit={{...h,base_url:c.evidence.base_url}} selection={selection}/>)}
    </div>)}
    {d.evidence.map((h,i)=><Source key={i} d={d} hit={h} selection={selection}/>)}
    {ledger&&!ledger.records.length&&!ledger.citations.length&&!d.evidence.length&&<p>当前项目暂无已登记参数或引用依据</p>}
  </>
}

interface ReviewPanelProps {
  file: PreviewFile | undefined
  files: readonly PreviewFile[]
  open: boolean
  setOpen: (open: boolean) => void
}

export function ReviewPanel(props: ReviewPanelProps){
  const desk=useReview()
  if(!desk?.task)return null
  return <ReviewTools d={desk} {...props}/>
}

type SelectionAnchor = { range: Range; x: number; atStart: boolean; frame: Element | null }

function SelectionPopup({anchor, dismiss, children}: {
  anchor: SelectionAnchor; dismiss: () => void; children: ReactNode
}) {
  const popup = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const node = popup.current!
    const {range, frame, atStart} = anchor
    const doc = range.startContainer.ownerDocument!
    const position = () => {
      const rects = Array.from(range.getClientRects()).filter(r => r.width && r.height)
      const edge = atStart ? rects[0] : rects.at(-1)
      if (!edge || !range.startContainer.isConnected) return
      const bounds = range.getBoundingClientRect()
      const offset = frame?.getBoundingClientRect()
      const x = (offset?.left ?? 0) + (frame?.clientLeft ?? 0) + edge.left + anchor.x
      const y = (offset?.top ?? 0) + (frame?.clientTop ?? 0)
      const gap = 8
      const top = y + bounds.top - gap - node.offsetHeight
      const bottom = y + bounds.bottom + gap
      const above = atStart || bounds.height <= edge.height + 2
      const fitsBelow = bottom + node.offsetHeight <= innerHeight - gap
      const preferred = (above && top >= gap) || (!fitsBelow && top >= gap)
        ? top : fitsBelow ? bottom : y + edge.top - node.offsetHeight - gap
      const clamp = (value:number, limit:number) => Math.max(gap, Math.min(value,limit - gap))
      node.style.left = clamp(x - node.offsetWidth / 2, innerWidth - node.offsetWidth) + 'px'
      node.style.top = clamp(preferred, innerHeight - node.offsetHeight) + 'px'
    }
    const outside = (event: Event) => {
      if (!event.composedPath().includes(node)) dismiss()
    }
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing) return
      event.preventDefault()
      event.stopPropagation()
      dismiss()
    }
    const scroll = (event: Event) => {
      if (event.composedPath().includes(node)) return
      if (node.querySelector('textarea')) position()
      else dismiss()
    }
    const observer = new ResizeObserver(position)
    observer.observe(node)
    position()
    const docs = new Set([document, doc])
    for (const target of docs) {
      target.addEventListener('pointerdown', outside, true)
      target.addEventListener('keydown', escape, true)
      target.addEventListener('scroll', scroll, true)
    }
    window.addEventListener('resize', position)
    return () => {
      observer.disconnect()
      for (const target of docs) {
        target.removeEventListener('pointerdown', outside, true)
        target.removeEventListener('keydown', escape, true)
        target.removeEventListener('scroll', scroll, true)
      }
      window.removeEventListener('resize', position)
    }
  }, [anchor, dismiss])
  return createPortal(<div ref={popup} className={css.pick} role="group" aria-label="选区操作"
    onMouseDown={e => { if ((e.target as Element).closest('button')) e.preventDefault() }}>
    {children}
  </div>, document.body)
}

function ReviewTools({d,file,files,open,setOpen}:ReviewPanelProps & {d:Desk}){
  const path=file?.path??''
  const [tab,setTab]=useState(file && !file.attachment && /\.(txt|md|markdown|mdx|pdf|xlsx?|docx|dwg|dxf)$/i.test(path) ? '审阅文本' : '意见')
  const [doc,setDoc]=useState<Doc>()
  const [sel,setSel]=useState<Quote>()
  const [mode,setMode]=useState('')
  const [body,setBody]=useState('')
  const [filter,setFilter]=useState('')
  const [hits,setHits]=useState<Quote[]>([])
  const [notice,setNotice]=useState('')
  const [limit,setLimit]=useState(150)
  const [edit,setEdit]=useState('')
  const panel=useRef<HTMLElement>(null)
  const [anchor,setAnchor]=useState<SelectionAnchor>()
  const dismiss=useMemo(()=>()=>{setAnchor(undefined);setMode('')},[])
  const locating = d.locate?.path === path
  useEffect(() => {
    if (locating) setOpen(true)
  }, [locating, setOpen])
  useEffect(() => {
    if (!open) dismiss()
  }, [open,dismiss])
  const notes=d.book.notes.filter(n=>!n.done)
  const pending=notes.filter(n=>n.kind!=='锁定'&&n.kind!=='建议'&&!readOnly(n.path))
  useEffect(()=>{
    let alive=true
    if(!file||file.attachment||!/\.(txt|md|markdown|mdx|pdf|xlsx?|docx|dwg|dxf)$/i.test(path))return
    setNotice('');setDoc(undefined);setSel(undefined)
    void d.request<Doc>('read',{path}).then(v=>{if(alive)setDoc(v)}).catch(e=>{if(alive)setNotice(e.message)})
    return ()=>{alive=false}
  },[path,d.changed])
  useEffect(()=>{
    const target=d.locate
    if(!target||!doc||target.path!==path)return
    const i=doc.rows.findIndex(([l,s])=>l===target.locator&&s.includes(target.quote))
    const row=i<0?doc.rows.findIndex(([,s])=>s.includes(target.quote)):i
    setTab('审阅文本')
    if(row>=0){
      setLimit(n=>Math.max(n,row+1))
      requestAnimationFrame(()=>{const el=panel.current?.querySelector('[data-pos="'+row+'"]');el?.scrollIntoView({block:'center'});el?.animate([{backgroundColor:'#ffe599'},{backgroundColor:'transparent'}],{duration:2600})})
    }else setNotice('原文已变更，无法精确定位')
    d.setLocate(undefined)
  },[doc,d.locate,path])
  useEffect(()=>{
    const root=panel.current?.closest('aside')
    if(!root||!file)return
    const onSelect=(event:Event)=>{
      if(event.type==='keyup' && !['ArrowUp','ArrowDown','ArrowLeft','ArrowRight','Home','End','PageUp','PageDown','a','A'].includes((event as KeyboardEvent).key))return
      if(event.type==='mouseup' && (event as MouseEvent).button!==0)return
      const inWord=event.currentTarget!==root
      const s=inWord?(event.currentTarget as Document).getSelection():window.getSelection()
      if(!s||s.isCollapsed||!s.rangeCount)return
      const start=s.getRangeAt(0).startContainer
      const el=start.nodeType===1?start as Element:start.parentElement
      if(!el)return
      if(inWord ? !el.closest('.paper') : !root.contains(el)||!el.closest('[data-pos], [role="tabpanel"]'))return
      const quote=s.toString().trim()
      if(!quote||quote.length>16384)return
      const row=el.closest<HTMLElement>('[data-pos]')?.dataset.pos
      const loc=row!==undefined?doc?.rows[Number(row)]?.[0]:doc?.rows.find(([,line])=>line.includes(quote))?.[0]
      const range=s.getRangeAt(0).cloneRange()
      const rects=Array.from(range.getClientRects()).filter(r=>r.width&&r.height)
      const atStart=s.focusNode===range.startContainer && s.focusOffset===range.startOffset
      const edge=atStart?rects[0]:rects.at(-1)
      if(!edge)return
      const x=event.type==='mouseup' && (event as MouseEvent).clientX
        ? (event as MouseEvent).clientX-edge.left : atStart?0:edge.width
      setAnchor({range,x,atStart,frame:inWord?el.ownerDocument.defaultView?.frameElement??null:null})
      setSel({path,quote,locator:loc??'选区',version:doc?.version??''});setMode('');setBody('');setNotice('')
    }
    root.addEventListener('mouseup',onSelect)
    root.addEventListener('keyup',onSelect)
    let attached:Document|null=null
    const attach=()=>{
      const frame=root.querySelector<HTMLIFrameElement>('[role="tabpanel"]:not([hidden]) iframe')
      if(!frame||!file.name.toLowerCase().endsWith('.docx')||frame.title!==file.name)return
      const next=frame.contentDocument
      if(!next||next===attached)return
      detach()
      attached=next
      attached.addEventListener('mouseup',onSelect)
      attached.addEventListener('keyup',onSelect)
    }
    const detach=()=>{
      attached?.removeEventListener('mouseup',onSelect)
      attached?.removeEventListener('keyup',onSelect)
      attached=null
    }
    attach()
    root.addEventListener('load',attach,true)
    return ()=>{root.removeEventListener('mouseup',onSelect);root.removeEventListener('keyup',onSelect);root.removeEventListener('load',attach,true);detach()}
  },[file,doc,path])
  async function save(kind:string){
    if(!sel||(!body.trim()&&kind!=='锁定'))return
    const ok=await d.update('note',{note:{...sel,kind,body}})
    if(ok){dismiss();setSel(undefined);setBody('');setNotice(kind==='建议'?'待确认建议已放在输入框上方':'已保存'+kind)}
  }
  async function search(q:string){
    if(!q.trim())return
    setOpen(true);setFilter(q);setTab('关联查找');setNotice('正在查找…')
    try{
      const v=await d.request<{hits:Quote[];skipped:string[];limited:boolean}>('search',{query:q,paths:files.filter(f=>!f.attachment).map(f=>f.path)})
      setHits(v.hits);setNotice((v.limited?'仅显示前 300 处':'共 '+v.hits.length+' 处')+(v.skipped.length?' · 未读 '+v.skipped.length+' 份':''))
    }catch(e){setNotice((e as Error).message)}
  }
  const tabs=['审阅文本','意见','历史','关联查找','依据与台账']
  return <section className={css.panel} ref={panel} aria-label="文件审阅" hidden={!open}>
    {open && <div className={css.row}>{tabs.map(t=><button key={t} aria-pressed={tab===t} disabled={t==='审阅文本'&&(!file||file.attachment)} onClick={()=>{setTab(tab===t?'':t);setNotice('')}}>{t}{t==='意见'?' '+notes.length:''}</button>)}</div>}
    {notice&&<div role="status">{notice}</div>}
    {sel&&anchor&&<SelectionPopup anchor={anchor} dismiss={dismiss}>
      <div className={css.row}>
        <button onClick={()=>{d.setInsert('请解释以下内容为什么这样写，列出依据和待核实条件。\n'+describe(sel));dismiss()}}><IconSparkleRegular size={15}/>问 AI</button>
        <button onClick={()=>{d.setInsert(describe(sel));dismiss()}}>加入对话</button>
        <button onClick={()=>{if(!d.refs.some(q=>describe(q)===describe(sel)))d.setRefs([...d.refs,sel]);dismiss()}}>多文件引用</button>
        {sel.version&&<>
          <button onClick={()=>setMode('批注')}>批注</button>
          {doc?.editable&&<><button onClick={()=>{setMode('建议');setBody(sel.quote)}}>局部修改</button>
          <button disabled={d.busy} onClick={()=>void save('锁定')}>锁定</button></>}
        </>}
        <button onClick={()=>{dismiss();void search(sel.quote)}}>查找全文</button>
        <button onClick={()=>{dismiss();setOpen(true);setTab('依据与台账')}}>出处</button>
        <button aria-label="取消选区" title="关闭" onClick={()=>{dismiss();setSel(undefined)}}><IconCloseOutlineRegular size={15}/></button>
      </div>
      {mode&&<form onSubmit={e=>{e.preventDefault();void save(mode)}}>
        <textarea aria-label={mode==='建议'?'修改后':'审阅意见'} autoFocus value={body} onChange={e=>setBody(e.target.value)}/>
        <button disabled={d.busy||!body.trim()||(mode==='建议'&&body===sel.quote)}>{mode==='建议'?'提交对比':'保存批注'}</button>
        {mode==='批注'&&<button type="button" onClick={()=>void save('待办')}>记为待办</button>}
      </form>}
    </SelectionPopup>}
    {open&&tab&&<div className={css.scroll}>
      {tab==='审阅文本'&&<>
        {!doc&&!notice&&<p>正在读取原文…</p>}
        {doc?.rows.slice(0,limit).map(([l,s],i)=><div className={css.line} data-pos={i} key={i}>
          <small>{l}</small><span>{s}</span>
        </div>)}
        {doc&&doc.rows.length>limit&&<button onClick={()=>setLimit(limit+150)}>继续查看</button>}
      </>}
      {tab==='意见'&&<>
        <button onClick={()=>void d.reload()}>刷新</button>
        <button disabled={!pending.length} onClick={()=>d.ask(pending)}>批量请 AI 拟改 · {pending.length}</button>
        {d.book.notes.length===0&&<p>还没有审阅意见</p>}
        {d.book.notes.slice().reverse().map(n=><article className={css.item} key={n.id}>
          <b>{n.done?'已处理':n.kind} · {n.path} · {n.locator}</b>
          <p>{n.quote}</p>
          {edit===n.id?<form onSubmit={e=>{e.preventDefault();void d.update('edit',{id:n.id,body}).then(ok=>{if(ok)setEdit('')})}}><textarea aria-label="编辑意见" value={body} onChange={e=>setBody(e.target.value)}/><button>保存</button></form>:<p>{n.body}</p>}
          <button onClick={()=>d.jump(n)}>定位原文</button>
          {!n.done&&n.kind!=='锁定'&&<button onClick={()=>{setEdit(n.id);setMode('');setBody(n.body)}}>编辑</button>}
          {!n.done&&n.kind!=='锁定'&&!readOnly(n.path)&&<button onClick={()=>d.ask([n])}>请 AI 拟改</button>}
          <button disabled={d.busy} onClick={()=>void d.update('status',{id:n.id,done:!n.done})}>{n.done?'重新打开':n.kind==='锁定'?'解除锁定':'标为已处理'}</button>
        </article>)}
      </>}
      {tab==='历史'&&<>
        {!d.book.history.length&&<p>还没有已接受的修改</p>}
        {d.book.history.slice().reverse().map(h=><article className={css.item} key={h.id}>
          <b>{h.path} · {new Date(h.time).toLocaleString()}</b>
          <del>{h.old}</del><ins>{h.new}</ins>
          <button disabled={d.busy} onClick={()=>void d.update('undo',{id:h.id})}>撤销这次修改</button>
        </article>)}
      </>}
      {tab==='关联查找'&&<>
        <form onSubmit={e=>{e.preventDefault();void search(filter)}}><input value={filter} aria-label="全文查找" onChange={e=>setFilter(e.target.value)}/><button>查找</button></form>
        {hits.map((q,i)=><button key={i} className={css.hit} onClick={()=>d.jump(q)}>{describe(q)}</button>)}
      </>}
      {tab==='依据与台账'&&<LedgerPanel d={d} selection={sel}/>}
    </div>}
  </section>
}
