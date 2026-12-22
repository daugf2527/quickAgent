import { connectStudio, fetchStudioFile, preview } from './quickagent-preview'
import { CommandRegistry, DecorationStore, EditorStore, Keymap, SearchController, type Match } from '@quick-editor/core'
import { createWorkbench } from '@quick-editor/core/shell'
import { editable, WordDocumentAdapter, type WordOp, replaceRange, formatRange, replacementOps, styleAt, runSlices } from './adapter'
import { blank, id, isText, makeCell, makeRow, paragraph, textOf, type Align, type Block, type DocxDocument, type TextRun } from './ast'
import { api } from './api-client'
import { headerContent, sidebarContent, statusContent } from './components/workbench'
import { sampleDocument } from './sample-doc'
import { WordSurface, type RangeInBlock } from './surface'

const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!
const app = $('#app')
const { header, sidebar, canvas, status } = createWorkbench(app)
header.innerHTML = headerContent(); sidebar.innerHTML = sidebarContent(); status.innerHTML = statusContent()
canvas.setAttribute('aria-label','文档画布')
const surface = new WordSurface(canvas, preview)
const notice = document.createElement('div'); notice.className = 'notice'; notice.hidden = true; notice.setAttribute('role','status'); app.append(notice)
const fileInput = $<HTMLInputElement>('#doc-file'), imageInput = $<HTMLInputElement>('#image-file')
const title = $<HTMLInputElement>('#doc-title'), kind = $<HTMLSelectElement>('#block-type')
const size = $<HTMLInputElement>('#font-size'), color = $<HTMLInputElement>('#font-color'), zoom = $<HTMLInputElement>('#zoom')
const searchBar = $('#search-bar'), query = $<HTMLInputElement>('#query'), replacement = $<HTMLInputElement>('#replacement')
const matchCase = $<HTMLInputElement>('#match-case')
const decorations = new DecorationStore(), search = new SearchController(WordDocumentAdapter, decorations)
const registry = new CommandRegistry<undefined>(), keymap = new Keymap<undefined>()
let store: EditorStore<DocxDocument, WordOp, Parameters<NonNullable<typeof WordDocumentAdapter.mapSelection>>[0], ReturnType<NonNullable<typeof WordDocumentAdapter.extractOutline>>[number]>
let unsubscribe = () => {}, active: RangeInBlock | undefined, selectedBlock: string | undefined, matches: Match[] = []
let current = 0, selectedOutline = '', busy = false, exported = false, online = false, composing = false, rendering = false
let lastInput: HTMLElement | undefined, noticeTimer: ReturnType<typeof setTimeout>, importAttempt = 0
let inputGroup = 0
const commandButtons = Array.from(document.querySelectorAll<HTMLButtonElement>('[data-command]'))
const buttons = (name: string) => commandButtons.filter(b => b.dataset.command === name)
const disabled = (name: string, v: boolean) => { for (const b of buttons(name)) b.disabled = v }
const pressed = (name: string, v: boolean) => { for (const b of buttons(name)) b.setAttribute('aria-pressed', String(v)) }
const add = (name: string, run: () => void, enabled?: () => boolean) => registry.register(name, { run, enabled })
const dispatch = (ops: WordOp[], key?: string) => { if (!preview) store.dispatch({ ops, coalesceKey: key }) }
function inform(text: string, error = false) {
  notice.textContent = text; notice.dataset.kind = error ? 'error' : 'ok'; notice.hidden = false
  clearTimeout(noticeTimer); noticeTimer = setTimeout(() => { notice.hidden = true }, error ? 6500 : 3500)
}
function report(err: unknown) { inform(err instanceof Error ? err.message : String(err),true) }
function setDoc(doc: DocxDocument, saved = false) {
  if (!doc.blocks.length) doc = { ...doc, blocks: [paragraph()] }
  unsubscribe(); active = undefined; selectedBlock = undefined; selectedOutline = ''; current = 0; exported = saved; lastInput = undefined; rendering = false
  store = new EditorStore(WordDocumentAdapter,doc)
  unsubscribe = store.subscribe(sync); sync(); canvas.scrollTo({top:0,left:0})
}
function maybeDiscard() { return !store.dirty || window.confirm('当前文档有未导出的修改，继续会丢弃这些修改。') }
function targetText() { return active && editable(store.doc,active.id) }
function targetBlock() { return store.doc.blocks.find(b => b.id === selectedBlock) }
function updateSelection() {
  if (rendering) return
  const selection = surface.selection()
  if (selection) { active = selection; selectedBlock = surface.target(selection.id)?.closest<HTMLElement>('[data-block]')?.dataset.block }
  syncToolbar()
}
function renderOutline() {
  const nav = $('#outline'), outline = WordDocumentAdapter.extractOutline!(store.doc)
  const fragment = document.createDocumentFragment()
  if (!outline.length) { const empty = document.createElement('p'); empty.className = 'empty-outline'; empty.textContent = '暂无标题'; fragment.append(empty) }
  for (const [i,item] of outline.entries()) {
    const node = document.createElement('button'); node.type = 'button'; node.dataset.id = item.id; node.dataset.level = String(item.level)
    const currentId = selectedOutline || outline[0].id
    if (currentId === item.id) node.setAttribute('aria-current','location')
    const label = document.createElement('span'); label.textContent = item.text; node.title = item.text
    const level = document.createElement('span'); level.className = 'outline-level'; level.textContent = i === 0 && item.level === 1 ? 'H1' : 'H' + item.level
    node.append(level,label); fragment.append(node)
  }
  nav.replaceChildren(fragment)
}
function renderMetadata() {
  const stats = WordDocumentAdapter.stats!(store.doc)
  $('#page-status').textContent = store.doc.page.widthMm === 210 && store.doc.page.heightMm === 297 ? 'A4' : store.doc.page.widthMm + ' × ' + store.doc.page.heightMm + ' mm'
  $('#words').textContent = String(stats.words) + ' 字'
  $('#paragraphs').textContent = String(stats.paragraphs) + ' 段'
  const meta = $('#metadata'); meta.replaceChildren()
  for (const [k,v] of [['修订',store.revision],['块',store.doc.blocks.length],['表格',stats.tables],['来源',store.doc.preservedPackageBase64 ? 'DOCX' : '新文档']]) {
    const dt = document.createElement('dt'), dd = document.createElement('dd'); dt.textContent = String(k); dd.textContent = String(v); meta.append(dt,dd)
  }
  const badge = $('#save-badge'); badge.dataset.dirty = String(store.dirty)
  badge.textContent = store.dirty ? '有未导出的修改' : exported ? '已导出 / 已载入' : '未修改'
  const c = $('#connection'); c.textContent = online ? '服务已连接' : '服务未连接'; c.dataset.online = String(online)
}
function syncToolbar() {
  if (!store) return
  const b = targetText(), outer = targetBlock(), s = styleAt(b?.runs ?? [], (active?.start ?? 0) + (active && active.end > active.start ? 1 : 0))
  kind.disabled = !outer || !isText(outer)
  kind.value = !b ? 'paragraph' : b.type === 'heading' ? 'h' + b.level : b.type === 'list_item' ? b.ordered ? 'number' : 'bullet' : 'paragraph'
  for (const name of ['bold','italic','underline'] as const) { pressed(name,s[name] ?? false); disabled(name,!b) }
  for (const name of ['left','center','right','justify'] as const) { pressed(name,!!b && 'align' in b && b.align === name); disabled(name,!b || !('align' in b)) }
  for (const [name,value] of [['list','bullet'],['numbers','number']]) { pressed(name,kind.value===value); disabled(name,kind.disabled) }
  if (document.activeElement !== size) size.value = s.fontSizePt === undefined ? '' : String(s.fontSizePt)
  if (document.activeElement !== color) color.value = s.color ?? '#20252c'
  size.disabled = color.disabled = !b
  disabled('undo',!store.canUndo); disabled('redo',!store.canRedo); disabled('export',busy)
  $('#table-tools').hidden = outer?.type !== 'table'; $('#image-tools').hidden = outer?.type !== 'image'
  if (outer?.type === 'table') { disabled('row-remove',outer.rows.length <= 1); disabled('col-remove',outer.rows.some(r => r.cells.length<=1)) }
}
function sync() {
  const keepFocus = !!active && !!document.activeElement?.closest('[data-edit]')
  if (!lastInput) {
    rendering = true; surface.render(store.doc)
    if (active && !surface.target(active.id)) active = undefined
    if (selectedBlock && !targetBlock()) selectedBlock = undefined
    if (keepFocus && active) surface.restore(active)
    rendering = false
  }
  if (document.activeElement !== title) title.value = store.doc.title
  renderOutline(); renderMetadata(); syncToolbar(); updateSearch()
}
function captureClick(event: Event) {
  const target = event.target instanceof Element ? event.target : null
  const block = target?.closest<HTMLElement>('[data-block]')?.dataset.block
  if (block) selectedBlock = block
  if (target?.closest('[data-edit]')) updateSelection()
  else if (block) { active = undefined; inputGroup++; syncToolbar() }
}
function changedRange(a: string,b: string): [number,number,string] {
  const old = Array.from(a), next = Array.from(b)
  let lo = 0, hi = 0
  while (lo < old.length && lo < next.length && old[lo] === next[lo]) lo++
  while (hi < old.length-lo && hi < next.length-lo && old[old.length-1-hi] === next[next.length-1-hi]) hi++
  return [old.slice(0,lo).join('').length, a.length-old.slice(old.length-hi).join('').length, next.slice(lo,next.length-hi).join('')]
}
function typedRuns(runs: readonly TextRun[], start: number,end: number,value: string): TextRun[] {
  // Preserve the run boundary and unmodeled OOXML properties on ordinary typing.
  let offset = 0
  for (const [i,r] of runs.entries()) {
    const right = offset+r.text.length
    if (start >= offset && end <= right && (start < right || start === end)) {
      const text = r.text.slice(0,start-offset)+value+r.text.slice(end-offset)
      return runs.map((run,j) => j===i ? { ...run,text } : run)
    }
    offset = right
  }
  return replaceRange(runs,start,end,value)
}
function recordInput(node: HTMLElement, inputType = 'insertText') {
  const id = node.dataset.edit!, b = editable(store.doc,id)
  if (!b) return
  const old = textOf(b.runs)
  const value = node.textContent === node.innerText || !node.querySelector('div,br') ? node.textContent ?? '' : node.innerText.replace(/\r\n?/g,'\n')
  if (old === value) return
  const [start,end,insert] = changedRange(old,value)
  const sel = surface.selection() ?? {id,start:start+insert.length,end:start+insert.length}
  active = sel; selectedBlock = node.closest<HTMLElement>('[data-block]')!.dataset.block
  const runs = typedRuns(b.runs,start,end,insert)
  lastInput = node
  try {
    dispatch([{type:'runs',id,runs}], inputGroup + ':' + id + ':' + inputType)
    rendering = true; surface.renderRuns(node,runs); surface.restore(sel); surface.highlight(matches,matches[current])
  } catch (e) { report(e) } finally { lastInput = undefined; rendering = false }
}
function enter(node: HTMLElement, line: boolean) {
  const sel = surface.selection(), item = editable(store.doc,node.dataset.edit!)
  if (!sel || !item) return
  const index = store.doc.blocks.findIndex(b => b.id === item.id)
  if (line || index < 0) {
    active = {id:item.id,start:sel.start+1,end:sel.start+1}
    dispatch([{type:'runs',id:item.id,runs:typedRuns(item.runs,sel.start,sel.end,'\n')}]); surface.restore(active); return
  }
  const next = item.type === 'list_item' ? { ...item,id:id(),runs:runSlices(item.runs,sel.end,Infinity) } : { ...paragraph(),runs:runSlices(item.runs,sel.end,Infinity) }
  active = {id:next.id,start:0,end:0}; selectedBlock = next.id
  dispatch([{type:'runs',id:item.id,runs:runSlices(item.runs,0,sel.start)},{type:'splice',index:index+1,remove:0,blocks:[next]}])
  surface.restore(active)
}
function beforeInput(event: InputEvent) {
  if (!(event.target instanceof HTMLElement) || !event.target.dataset.edit || composing || event.isComposing) return
  if (event.inputType === 'insertParagraph' || event.inputType === 'insertLineBreak') { event.preventDefault(); enter(event.target,event.inputType === 'insertLineBreak') }
  if (event.inputType === 'historyUndo' || event.inputType === 'historyRedo') { event.preventDefault(); undo(event.inputType === 'historyUndo') }
}
function align(align: Align) {
  const b = targetText()
  if (!b || !('align' in b) || b.align === align) return
  const index = store.doc.blocks.findIndex(x => x.id === b.id)
  if (index >= 0) dispatch([{type:'block',block:{...b,align}}])
  else {
    const t = targetBlock(); if (t?.type !== 'table') return
    dispatch([{type:'block',block:{...t,rows:t.rows.map(r => ({...r,cells:r.cells.map(c => ({...c,blocks:c.blocks.map(p => p.id === b.id ? {...p,align} : p)}))}))}}])
  }
  if (active) surface.restore(active)
}
function setKind(k: string) {
  const b = targetBlock(); if (!b || !isText(b)) return
  const data = { id:b.id, runs:b.runs }, align = 'align' in b ? b.align : 'left'
  let block: Block
  if (k === 'number' || k === 'bullet') block = { ...data,type:'list_item',ordered:k==='number',level:b.type==='list_item'?b.level:0 }
  else if (k === 'h1' || k === 'h2' || k === 'h3') block = { ...data,type:'heading',level:Number(k[1]) as 1|2|3,align }
  else block = { ...data,type:'paragraph',align }
  dispatch([{type:'block',block}]); if (active) surface.restore(active)
}
function format(style: Partial<TextRun>) {
  const b = targetText(); if (!b || !active || !b.runs.length) return
  const {start,end} = active, whole = start===end
  dispatch([{type:'runs',id:b.id,runs:formatRange(b.runs,whole?0:start,whole?Infinity:end,style)}])
  if (active) surface.restore(active)
}
function formatting(name: 'bold'|'italic'|'underline') {
  const b = targetText(); if (!b || !active) return
  const start = active.start+(active.end>active.start?1:0)
  format({[name]:!(styleAt(b.runs,start)[name] ?? (name==='bold' && b.type==='heading'))})
}
function insert(block: Block, extra: WordOp[] = []) {
  const i = selectedBlock ? store.doc.blocks.findIndex(b => b.id === selectedBlock) : -1
  selectedBlock = block.id; active = undefined
  dispatch([...extra,{type:'splice',index:i < 0 ? store.doc.blocks.length : i+1,remove:0,blocks:[block]}])
  if (block.type === 'table') { const key = block.rows[0].cells[0].blocks[0].id; active = {id:key,start:0,end:0}; surface.restore(active); surface.show(key) }
  else canvas.querySelector<HTMLElement>('[data-block="' + CSS.escape(block.id) + '"]')?.scrollIntoView({block:'center',behavior:'smooth'})
  syncToolbar()
}
function tableAction(action: 'row-add'|'row-remove'|'col-add'|'col-remove') {
  const t = targetBlock(); if (t?.type !== 'table') return
  const cell = active && surface.target(active.id)?.closest<HTMLElement>('td')
  const row = Number(cell ? cell.dataset.row : t.rows.length-1), col = Number(cell ? cell.dataset.col : 0)
  let rows = t.rows
  if (action === 'row-add') rows = [...rows.slice(0,row+1),makeRow(t.rows[row].cells.length),...rows.slice(row+1)]
  if (action === 'row-remove' && rows.length>1) rows = rows.filter((_,i) => i!==row)
  if (action === 'col-add') rows = rows.map(r => ({...r,cells:[...r.cells.slice(0,col+1),makeCell(),...r.cells.slice(col+1)]}))
  if (action === 'col-remove' && rows.every(r => r.cells.length>1)) rows = rows.map(r => ({...r,cells:r.cells.filter((_,i) => i!==col)}))
  if (rows !== t.rows) dispatch([{type:'block',block:{...t,rows}}])
}
function deleteBlock() {
  const b = targetBlock(); if (!b) return
  const i = store.doc.blocks.indexOf(b), ops: WordOp[] = [{type:'splice',index:i,remove:1,blocks:store.doc.blocks.length===1?[paragraph()]:[]}]
  if (b.type==='image' && !store.doc.blocks.some(c => c.id!==b.id && c.type==='image' && c.mediaId===b.mediaId)) ops.push({type:'media',id:b.mediaId})
  active = undefined; dispatch(ops)
}
function undo(back: boolean) { inputGroup++; return back ? store.undo() : store.redo() }
function updateSearch() {
  matches = search.find(store.doc,searchBar.hidden?'':query.value,{caseSensitive:matchCase.checked})
  current = Math.min(current,Math.max(matches.length-1,0))
  $('#matches').textContent = matches.length ? (current+1) + ' / ' + matches.length : '0 个匹配'
  for (const name of ['previous','next','replace','replace-all']) disabled(name,!matches.length)
  const all = decorations.list().filter(d => d.kind === 'search')
  surface.highlight(all,all[current])
}
function searchMove(step: number) {
  if (!matches.length) return
  current = (current+step+matches.length)%matches.length; updateSearch(); surface.show(matches[current].id)
}
function replace(all: boolean) {
  if (!matches.length) return
  const edits = all ? matches : [matches[current]]
  dispatch([...search.replace(edits,replacement.value,(m,value) => replacementOps(store.doc,m,value))])
  if (all) inform('已替换 ' + edits.length + ' 处')
  else if (matches[current]) surface.show(matches[current].id)
}
function zoomTo(value: number) {
  zoom.value = String(Math.min(Number(zoom.max),Math.max(50,value)))
  surface.zoom(Number(zoom.value)); $('.zoom-value').textContent = zoom.value + '%'
}
async function importDoc(file: File) {
  if (preview) return
  if (!/\.docx$/i.test(file.name)) { inform('仅支持 .docx 文件',true); return }
  if (!maybeDiscard()) return
  const attempt = ++importAttempt, before = store, revision = store.revision
  try {
    const doc = await api.parse(file)
    if (attempt !== importAttempt || before !== store) return
    if (revision !== store.revision && !maybeDiscard()) return
    setDoc(doc,true); online = true; renderMetadata(); inform('已载入 ' + file.name)
  } catch(e) { report(e) }
}
async function exportDoc() {
  if (busy) return
  const snapshot = store, point = snapshot.checkpoint
  busy = true; syncToolbar()
  try {
    const blob = await api.export(snapshot.doc), url = URL.createObjectURL(blob)
    const a = document.createElement('a'); a.href = url; a.download = (snapshot.doc.title.replace(/[\\/:*?"<>|]/g,'_').trim() || '文档') + '.docx'
    document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url),30_000)
    online = true
    if (store===snapshot) { exported = true; lastInput = document.activeElement as HTMLInputElement; try { snapshot.markSaved(point) } finally { lastInput = undefined } }
    inform('已导出 ' + a.download)
  } catch(e) { report(e) } finally { busy = false; syncToolbar() }
}
async function importImage(file: File) {
  if (!/^image\/(png|jpeg|gif|bmp)$/.test(file.type) || file.size>15*1024*1024) { inform('请选择 15 MiB 以内的 PNG、JPEG、GIF 或 BMP',true); return }
  const snapshot = store
  try {
    const url = await new Promise<string>((resolve,reject) => { const reader = new FileReader(); reader.onload = () => resolve(String(reader.result)); reader.onerror = reject; reader.readAsDataURL(file) })
    const image = new Image(); image.src = url; await image.decode()
    const mediaId = id(), scale = Math.min(1,580/image.naturalWidth)
    if (store!==snapshot) return
    insert({id:id(),type:'image',mediaId,widthPx:Math.max(1,Math.round(image.naturalWidth*scale)),heightPx:Math.max(1,Math.round(image.naturalHeight*scale)),alt:file.name},
      [{type:'media',id:mediaId,media:{mime:file.type,dataBase64:url.slice(url.indexOf(',')+1)}}])
  } catch(e) { report(e) }
}

add('sample',() => { if (maybeDiscard()) setDoc(sampleDocument()) })
add('new',() => { if (maybeDiscard()) { setDoc(blank()); const b = store.doc.blocks[0]; surface.restore({id:b.id,start:0,end:0}) } })
add('open',() => fileInput.click()); add('export',() => { void exportDoc() }); add('image',() => imageInput.click())
add('undo',() => undo(true)); add('redo',() => undo(false))
add('outline',() => { sidebar.hidden = !sidebar.hidden; pressed('outline',!sidebar.hidden) })
add('search',() => { searchBar.hidden = false; updateSearch(); query.focus(); query.select() })
add('close-search',() => { searchBar.hidden = true; updateSearch(); if (active) surface.restore(active) })
add('previous',() => searchMove(-1)); add('next',() => searchMove(1)); add('replace',() => replace(false)); add('replace-all',() => replace(true))
for (const name of ['left','center','right','justify'] as const) add(name,() => align(name))
for (const name of ['bold','italic','underline'] as const) add(name,() => formatting(name),() => !!targetText())
for (const name of ['row-add','row-remove','col-add','col-remove'] as const) add(name,() => tableAction(name))
add('list',() => setKind(kind.value==='bullet'?'paragraph':'bullet')); add('numbers',() => setKind(kind.value==='number'?'paragraph':'number'))
add('table',() => insert({type:'table',id:id(),rows:[makeRow(3),makeRow(3)]})); add('delete-block',deleteBlock)
add('zoom-in',() => zoomTo(Number(zoom.value)+5)); add('zoom-out',() => zoomTo(Number(zoom.value)-5)); add('zoom-reset',() => zoomTo(100))
for (const [key,name] of [['mod+z','undo'],['mod+shift+z','redo'],['mod+y','redo'],['mod+s','export'],['mod+f','search'],['mod+b','bold'],['mod+i','italic'],['mod+u','underline']]) keymap.bind(key,name)
app.addEventListener('pointerdown',e => { if (e.target instanceof Element && e.target.closest('[data-command]')) e.preventDefault() })
app.addEventListener('click',e => {
  const action = e.target instanceof Element ? e.target.closest<HTMLButtonElement>('[data-command]') : null
  if (action?.dataset.command) { inputGroup++; try { registry.execute(action.dataset.command,undefined) } catch(err) { report(err) } }
})
canvas.addEventListener('pointerup',() => { inputGroup++; updateSelection() })
canvas.addEventListener('focusin',captureClick); canvas.addEventListener('click',captureClick)
canvas.addEventListener('beforeinput',e => beforeInput(e as InputEvent))
canvas.addEventListener('input', e => { if (!composing && e.target instanceof HTMLElement && e.target.matches('[data-edit]')) recordInput(e.target,(e as InputEvent).inputType) })
canvas.addEventListener('compositionstart',() => { composing = true; inputGroup++ })
canvas.addEventListener('compositionend',e => { composing = false; if (e.target instanceof HTMLElement && e.target.matches('[data-edit]')) recordInput(e.target,'composition') })
canvas.addEventListener('keydown',e => { if (['ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(e.key)) inputGroup++ })
document.addEventListener('selectionchange',updateSelection)
document.addEventListener('keydown',e => {
  if (e.key === 'Escape' && !searchBar.hidden) { e.preventDefault(); registry.execute('close-search',undefined) }
  else if (!preview && !(e.target instanceof HTMLInputElement && /^(z|y)$/i.test(e.key))) keymap.handle(e,registry,undefined)
})
$('#outline').addEventListener('click',e => {
  const target = e.target instanceof Element && e.target.closest<HTMLButtonElement>('[data-id]')
  if (!target || !target.dataset.id) return
  selectedOutline = target.dataset.id; surface.show(selectedOutline); renderOutline()
  $('#outline').querySelector<HTMLElement>('[aria-current]')?.focus({preventScroll:true})
})
kind.addEventListener('change',() => setKind(kind.value))
size.addEventListener('change',() => { if (size.value && size.validity.valid) format({fontSizePt:Number(size.value)}) })
color.addEventListener('change',() => format({color:color.value}))
title.addEventListener('change',() => { const next = title.value.trim() || '未命名文档'; if (next!==store.doc.title) dispatch([{type:'title',title:next}]); title.value = next })
title.addEventListener('keydown',e => { if (e.key === 'Enter') title.blur() })
zoom.addEventListener('input',() => zoomTo(Number(zoom.value)))
query.addEventListener('input',() => { current = 0; updateSearch(); if (matches.length) surface.show(matches[0].id) })
query.addEventListener('keydown',e => { if(e.key==='Enter'){ e.preventDefault(); searchMove(e.shiftKey?-1:1) } })
matchCase.addEventListener('change',() => { current = 0; updateSearch() })
fileInput.addEventListener('change',() => { const file = fileInput.files?.[0]; fileInput.value = ''; if (file) void importDoc(file) })
imageInput.addEventListener('change',() => { const file = imageInput.files?.[0]; imageInput.value = ''; if (file) void importImage(file) })
const fileDrop = (e: DragEvent) => e.dataTransfer?.types.includes('Files')
canvas.addEventListener('dragover',e => { if (fileDrop(e)) { e.preventDefault(); canvas.classList.add('drop-ready') } })
canvas.addEventListener('dragleave',e => { if (!(e.relatedTarget instanceof Node && canvas.contains(e.relatedTarget))) canvas.classList.remove('drop-ready') })
canvas.addEventListener('drop',e => { if (fileDrop(e)) { e.preventDefault(); canvas.classList.remove('drop-ready'); const file = e.dataTransfer?.files[0]; if (file) void importDoc(file) } })
const narrow = matchMedia('(max-width: 720px)')
const updateViewport = () => { sidebar.hidden = preview || narrow.matches; pressed('outline',!sidebar.hidden) }
narrow.addEventListener('change',updateViewport); updateViewport()
setDoc(blank())
if (preview) {
  document.documentElement.dataset.preview = 'true'
  zoom.max = '200'
  zoomTo(125)
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !event.defaultPrevented && parent !== window)
      parent.postMessage({type:'quickagent:preview-escape'}, location.origin)
  })
  title.readOnly = true
  for (const node of document.querySelectorAll<HTMLElement>('.ribbon-group, .contextbar, #save-badge, #replacement, [data-command="replace"], [data-command="replace-all"], [data-command="open"], [data-command="export"]')) {
    if (node.querySelector('[data-command="outline"], [data-command="search"]')) {
      for (const child of node.children) if (!(child instanceof HTMLElement && ['outline','search'].includes(child.dataset.command ?? ''))) (child as HTMLElement).style.display = 'none'
    } else node.style.display = 'none'
  }
}
const hosted = connectStudio({ kind: 'word', theme(value) { document.documentElement.dataset.theme = value }, error: report, async load(url, name, signal, reload) {
  if (!preview && !maybeDiscard()) return
  const before = store, revision = store.revision
  const file = await fetchStudioFile(url, name, signal)
  const doc = await api.parse(file)
  if (signal.aborted || (!preview && (before !== store || (revision !== store.revision && !maybeDiscard())))) return
  const scroll = canvas.scrollTop
  setDoc(doc,true); online = true; renderMetadata()
  if (!preview) inform('已载入 ' + name)
  if (reload) canvas.scrollTop = scroll
} })
if (!hosted) setDoc(sampleDocument())
void api.health().then(result => { online = result.ok }).catch(() => { online = false }).finally(renderMetadata)

