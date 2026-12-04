import { connectStudio, embed, fetchStudioFile } from './quickagent-preview'
import '@quick-editor/core/shell.css'
import 'katex/dist/katex.min.css'
import './styles/studio.css'
import './styles/prose.css'
import { CommandRegistry, DecorationStore, EditorStore, Keymap, SearchController, TextLineIndex, replaceAllOp,
  type Match, type TextDoc, type TextReplaceOp, type TextSelection } from '@quick-editor/core'
import { MarkdownAdapter, type OutlineItem } from './markdown-adapter'
import { continueList, indent, inlineCode, insertBlock, prefixLines, replace, toggleTask, wrap, type FormatEdit } from './formatting'
import { renderMarkdown, type Preview } from './renderer'
import { fillDiagrams, type Theme } from './diagrams'
import { buildWorkbench, type ViewMode, updateThemeButton } from './components/workbench'
import { decodeFile, defaultFormat, download, encodeFile, standaloneHtml, type FileFormat } from './files'
import { SAMPLE, SAMPLE_NAME } from './sample-doc'

const ui = buildWorkbench(document.querySelector('#app')!)
const { source, article, preview, outline } = ui
const sample = { title: SAMPLE_NAME, text: SAMPLE }
const adapter = new MarkdownAdapter()
const searcher = new SearchController(adapter, new DecorationStore())
const commands = new CommandRegistry<void>(), keys = new Keymap<void>()
let store: EditorStore<TextDoc, TextReplaceOp, TextSelection, OutlineItem>
let unsubscribe = () => {}
let format = defaultFormat
let mode: ViewMode = 'split', collapsed = matchMedia('(max-width: 720px)').matches
let theme: Theme = 'light'
try { if (localStorage.getItem('md-theme') === 'dark') theme = 'dark' } catch { /* storage disabled */ }
let index = new TextLineIndex(''), outlineItems: OutlineItem[] = []
let wraps = true, visualLines: number[] = []
const measure = ui.query<HTMLElement>('.source-measure')
let layoutFrame = 0
function scheduleSourceLayout() {
  if (!layoutFrame) layoutFrame = requestAnimationFrame(layoutSource)
}
function layoutSource() {
  cancelAnimationFrame(layoutFrame); layoutFrame = 0
  if (ui.sourcePane.hidden || !source.clientWidth) return
  const labels = [...ui.lineNumbers.children] as HTMLElement[]
  const height = Number.parseFloat(getComputedStyle(source).lineHeight)
  let sizes: number[] = []
  if (wraps) {
    measure.style.width = source.clientWidth + 'px'
    sizes = [...measure.children].map(node => node.getBoundingClientRect().height || height)
  }
  visualLines = []; let offset = 0
  labels.forEach((label, i) => {
    visualLines.push(offset)
    const size = sizes[i] ?? height
    label.style.height = size + 'px'; offset += size
  })
  ui.gutter.scrollTop = source.scrollTop
}
let currentMatches: Match[] = [], activeMatch = -1
let previewData: Preview, renderedDoc: TextDoc | undefined, renderedTheme: Theme | undefined
let diagrams: AbortController | undefined, diagramSource: string[] = []
let renderTimer = 0, notificationTimer = 0, notice = '', openRequest = 0
let typingCommit = false, composing = false, typingEpoch = 0
let beforeInput: TextSelection | undefined, compositionStart: TextSelection | undefined
let lastTyped: { end: number; type: string } | undefined
let scrollLock: HTMLElement | undefined, scrollUntil = 0

const selection = (): TextSelection => ({ start: source.selectionStart, end: source.selectionEnd })
const options = () => ({ caseSensitive: ui.caseSensitive.checked })
function setSelection(next: TextSelection, reveal = false, focus = false) {
  store.setSelection(next)
  source.setSelectionRange(next.start, next.end)
  if (focus) source.focus({ preventScroll: true })
  if (reveal && !ui.sourcePane.hidden) revealLine(index.offsetToLineCol(next.start).line)
  showCursor()
}
function breakTyping() { lastTyped = undefined; typingEpoch++ }
function say(message: string) {
  notice = message; showStatus()
  clearTimeout(notificationTimer)
  notificationTimer = window.setTimeout(() => { notice = ''; showStatus() }, 3500)
}
function showStatus() {
  ui.query('.status-doc').textContent = notice || (store.dirty ? '有未保存修改' : '无未保存修改')
  ui.query<HTMLElement>('.dirty-dot').hidden = !store.dirty
  ui.query('.status-encoding').textContent = 'UTF-8 · ' + (format.eol === '\n' ? 'LF' : format.eol === '\r\n' ? 'CRLF' : 'CR')
  ui.button('undo').disabled = !store.canUndo; ui.button('redo').disabled = !store.canRedo
}
function showCursor() {
  const { line, col } = index.offsetToLineCol(source.selectionStart)
  ui.query('.status-cursor').textContent = '行 ' + (line + 1) + '，列 ' + (col + 1)
  const current = [...outlineItems].reverse().find(item => item.offset <= source.selectionStart) ?? outlineItems[0]
  for (const button of outline.querySelectorAll('button')) {
    if (button.dataset.id === current?.id) button.setAttribute('aria-current', 'location')
    else button.removeAttribute('aria-current')
  }
  ui.lineNumbers.style.setProperty('--active-line', String(line))
}
function redrawOutline() {
  const contents = outlineItems.map(item => {
    const button = document.createElement('button')
    button.type = 'button'; button.dataset.id = item.id; button.title = item.label
    button.style.setProperty('--depth', String(item.level - 1)); button.textContent = item.label
    return button
  })
  if (contents.length) outline.replaceChildren(...contents)
  else { const empty = document.createElement('p'); empty.textContent = '暂无标题'; outline.replaceChildren(empty) }
  ui.query('[data-outline-count]').textContent = String(contents.length)
}
function redrawPreview() {
  if (!store) return
  clearTimeout(renderTimer)
  if (ui.previewPane.hidden || (renderedDoc === store.doc && renderedTheme === theme)) return
  const oldScroll = preview.scrollTop
  const oldTask = article.contains(document.activeElement) ? document.activeElement?.closest<HTMLElement>('[data-task-offset]')?.dataset.taskOffset : undefined
  const oldFigures = Array.from(article.querySelectorAll<HTMLElement>('[data-diagram]:not([aria-busy])'))
  const reusable = new Map<number, HTMLElement>()
  if (renderedTheme === theme) for (const figure of oldFigures) reusable.set(Number(figure.dataset.diagram), figure)
  const next = renderMarkdown(adapter.analyze(store.doc))
  diagrams?.abort(); diagrams = new AbortController()
  article.innerHTML = next.html || '<p class="empty-preview">暂无内容</p>'
  for (const figure of article.querySelectorAll<HTMLElement>('[data-diagram]')) {
    const id = Number(figure.dataset.diagram), cached = reusable.get(id)
    if (cached && diagramSource[id] === next.diagrams[id]) figure.replaceWith(cached)
  }
  renderedDoc = store.doc; renderedTheme = theme; previewData = next; diagramSource = next.diagrams
  if (oldTask !== undefined) article.querySelector<HTMLInputElement>('[data-task-offset="' + oldTask + '"] input')?.focus({ preventScroll: true })
  preview.scrollTop = oldScroll
  void fillDiagrams(article, next.diagrams, theme, diagrams.signal)
}
let painted: TextDoc | undefined
let applyingExternal = false
function notifyEmbedChange() {
  if (!embed || applyingExternal || parent === window) return
  parent.postMessage({ type: 'quickagent:md-change', text: store.doc.text, dirty: store.dirty }, location.origin)
}
function redraw() {
  if (painted !== store.doc) {
    painted = store.doc; const doc = store.doc
    notifyEmbedChange()
    if (source.value !== doc.text) {
      const top = source.scrollTop, left = source.scrollLeft
      source.value = doc.text; source.scrollTop = top; source.scrollLeft = left
    }
    index = new TextLineIndex(doc.text)
    const numbers = document.createDocumentFragment(), ruler = document.createDocumentFragment()
    // Both tracks use the editor's font and width; soft wraps do not create source lines.
    doc.text.split('\n').forEach((line, i) => {
      const label = document.createElement('div'); label.textContent = String(i + 1); numbers.append(label)
      const row = document.createElement('div'); row.textContent = line || '\u200b'; ruler.append(row)
    })
    ui.lineNumbers.replaceChildren(numbers); measure.replaceChildren(ruler)
    scheduleSourceLayout()
    ui.query('[data-title]').textContent = doc.title
    outlineItems = adapter.extractOutline(doc); redrawOutline()
    const { words, minutes, characters } = adapter.stats(doc)
    ui.query('.status-stats').textContent = words + ' 词 · ' + characters + ' 字符 · ' + minutes + ' 分钟阅读'
    if (!ui.finder.hidden) refreshSearch()
    if (typingCommit) { clearTimeout(renderTimer); renderTimer = window.setTimeout(redrawPreview, 125) }
    else redrawPreview()
  }
  if (store.selection) setSelection(store.selection)
  showStatus()
}
function mount(doc: TextDoc, nextFormat: FileFormat = defaultFormat) {
  unsubscribe(); breakTyping(); beforeInput = undefined; format = nextFormat; notice = ''
  activeMatch = -1; scrollUntil = 0; scrollLock = undefined
  store = new EditorStore(adapter, doc)
  store.setSelection({ start: 0, end: 0 })
  unsubscribe = store.subscribe(redraw)
  redraw(); source.scrollTop = 0; source.scrollLeft = 0; preview.scrollTop = 0
}
function setMode(next: ViewMode) {
  mode = next; ui.canvas.dataset.mode = next
  ui.sourcePane.hidden = next === 'preview'; ui.previewPane.hidden = next === 'edit'
  scheduleSourceLayout()
  for (const id of ['edit', 'split', 'preview'] as const) ui.button(id).setAttribute('aria-pressed', String(id === next))
  redrawPreview()
}
function setTheme(next: Theme, persist = false) {
  theme = next; document.documentElement.dataset.theme = next
  updateThemeButton(ui.button('theme'), next === 'dark')
  if (persist) try { localStorage.setItem('md-theme', next) } catch { /* storage disabled */ }
  if (store) redrawPreview()
}
function updateOutlineToggle() {
  ui.sidebar.hidden = collapsed; ui.button('outline').setAttribute('aria-expanded', String(!collapsed))
}
function revealLine(line: number, smooth = false) {
  const spacing = Number.parseFloat(getComputedStyle(source).lineHeight)
  if (layoutFrame) layoutSource()
  const position = visualLines[line] ?? line * spacing
  const lineHeight = (visualLines[line + 1] ?? position + spacing) - position
  if (!smooth && position >= source.scrollTop && position + Math.min(lineHeight, source.clientHeight) <= source.scrollTop + source.clientHeight) return
  source.scrollTo({ top: Math.max(0, position - spacing * 2), behavior: smooth ? 'smooth' : 'instant' })
}
function syncScroll(from: HTMLElement, to: HTMLElement) {
  if (from === source) ui.gutter.scrollTop = source.scrollTop
  const now = performance.now()
  if (mode !== 'split' || now < scrollUntil || scrollLock === from) return
  const max = from.scrollHeight - from.clientHeight
  if (max <= 0 || to.scrollHeight <= to.clientHeight) return
  scrollLock = to
  to.scrollTop = from.scrollTop / max * (to.scrollHeight - to.clientHeight)
  requestAnimationFrame(() => requestAnimationFrame(() => { if (scrollLock === to) scrollLock = undefined }))
}
source.addEventListener('scroll', () => syncScroll(source, preview))
preview.addEventListener('scroll', () => syncScroll(preview, source))
outline.addEventListener('click', event => {
  const id = (event.target as HTMLElement).closest('button')?.dataset.id
  const item = outlineItems.find(item => item.id === id)
  if (!item) return
  breakTyping(); scrollUntil = performance.now() + 600
  setSelection({ start: item.offset, end: item.offset }, false, !ui.sourcePane.hidden)
  if (!ui.sourcePane.hidden) revealLine(item.line, true)
  redrawPreview()
  const target = article.querySelector<HTMLElement>('#' + item.id)
  if (target && !ui.previewPane.hidden) {
    const top = preview.scrollTop + target.getBoundingClientRect().top - preview.getBoundingClientRect().top - 24
    preview.scrollTo({ top, behavior: 'smooth' })
  }
})

function syncNativeInput(type: string, previous = beforeInput ?? store.selection ?? selection()) {
  const before = store.doc.text, after = source.value, next = selection()
  beforeInput = undefined
  if (before === after) { store.setSelection(next); showCursor(); return }
  let start = 0, oldEnd = before.length, newEnd = after.length
  // Use the native selection for the common case; identical adjacent characters can make a generic diff ambiguous.
  const inserted = after.length - before.length + previous.end - previous.start
  if (inserted >= 0 && after.startsWith(before.slice(0, previous.start)) && after.endsWith(before.slice(previous.end)) &&
      next.start === previous.start + inserted && type.startsWith('insert')) {
    start = previous.start; oldEnd = previous.end; newEnd = start + inserted
  } else if (type === 'deleteContentBackward' && previous.start === previous.end && next.start <= previous.start &&
      before.slice(0, next.start) + before.slice(previous.end) === after) {
    start = newEnd = next.start; oldEnd = previous.end
  } else {
    while (start < oldEnd && start < newEnd && before[start] === after[start]) start++
    while (oldEnd > start && newEnd > start && before[oldEnd - 1] === after[newEnd - 1]) { oldEnd--; newEnd-- }
  }
  const mergeable = previous.start === previous.end && /^(?:insertText|deleteContentBackward|deleteContentForward)$/.test(type)
  if (!mergeable || lastTyped?.type !== type || lastTyped.end !== previous.start) breakTyping()
  lastTyped = mergeable ? { end: next.start, type } : undefined
  typingCommit = true
  try { store.dispatch({ ops: [replace(start, oldEnd, after.slice(start, newEnd))], selectionBefore: previous,
    selectionAfter: next, coalesceKey: mergeable ? type + ':' + typingEpoch : undefined }) }
  finally { typingCommit = false }
}
source.addEventListener('beforeinput', event => {
  const input = event as InputEvent
  if (input.inputType === 'historyUndo' || input.inputType === 'historyRedo') {
    event.preventDefault(); commands.execute(input.inputType === 'historyUndo' ? 'undo' : 'redo', undefined); return
  }
  beforeInput = selection()
})
source.addEventListener('input', event => { if (!composing) syncNativeInput((event as InputEvent).inputType ?? 'insertText') })
source.addEventListener('compositionstart', () => { composing = true; compositionStart = selection(); breakTyping() })
source.addEventListener('compositionend', () => {
  composing = false; syncNativeInput('composition', compositionStart); compositionStart = undefined
})
source.addEventListener('select', () => { if (!composing) { store.setSelection(selection()); showCursor() } })
source.addEventListener('pointerdown', breakTyping)
source.addEventListener('keyup', () => { if (!composing) { store.setSelection(selection()); showCursor() } })

function applyFormat(edit: FormatEdit) {
  breakTyping()
  if (mode === 'preview') setMode('split')
  store.dispatch({ ops: edit.ops, selectionBefore: selection(), selectionAfter: edit.selection })
  setSelection(edit.selection, true, true)
}
function refreshSearch() {
  currentMatches = searcher.find(store.doc, ui.search.value, options())
  activeMatch = currentMatches.length ? Math.min(activeMatch, currentMatches.length - 1) : -1
  ui.query('[data-matches]').textContent = (activeMatch + 1) + ' / ' + currentMatches.length
  for (const key of ['previous', 'next', 'replace', 'replace-all']) ui.button(key).disabled = !currentMatches.length
}
function moveSearch(step: number) {
  if (!currentMatches.length) return
  if (mode === 'preview') setMode('split')
  activeMatch = activeMatch < 0 ? (step < 0 ? currentMatches.length - 1 : 0) : (activeMatch + step + currentMatches.length) % currentMatches.length
  breakTyping(); setSelection(currentMatches[activeMatch], true); refreshSearch()
}
function replaceSearch(all: boolean) {
  if (!currentMatches.length) return
  const match = currentMatches[Math.max(0, activeMatch)]
  const ops = all ? replaceAllOp(store.doc, ui.search.value, ui.replacement.value, options()) : [replace(match.start, match.end, ui.replacement.value)]
  breakTyping(); store.dispatch({ ops, selectionBefore: selection() })
  say('已替换 ' + ops.length + ' 处')
  activeMatch = -1; moveSearch(1)
}
function showSearch() {
  ui.finder.hidden = false; ui.button('search').setAttribute('aria-expanded', 'true')
  ui.search.focus(); ui.search.select(); refreshSearch()
}
function closeSearch() {
  ui.finder.hidden = true; ui.button('search').setAttribute('aria-expanded', 'false'); searcher.find(store.doc, '')
  if (mode === 'preview') ui.button('search').focus()
  else source.focus({ preventScroll: true })
}
ui.search.addEventListener('input', () => { activeMatch = -1; refreshSearch(); moveSearch(1) })
ui.caseSensitive.addEventListener('change', () => { activeMatch = -1; refreshSearch(); moveSearch(1) })
ui.finder.addEventListener('keydown', event => {
  if (event.key === 'Enter' && event.target === ui.search) { event.preventDefault(); moveSearch(event.shiftKey ? -1 : 1) }
  if (event.key === 'Enter' && event.target === ui.replacement) { event.preventDefault(); replaceSearch(event.ctrlKey || event.metaKey) }
  if (event.key === 'Escape') { event.preventDefault(); closeSearch() }
})

article.addEventListener('change', event => {
  const input = event.target
  if (!(input instanceof HTMLInputElement) || input.type !== 'checkbox') return
  const offset = Number(input.closest<HTMLElement>('[data-task-offset]')?.dataset.taskOffset)
  const op = renderedDoc === store.doc && toggleTask(store.doc.text, offset, input.checked)
  if (op) { breakTyping(); store.dispatch({ ops: [op], selectionBefore: selection() }) }
  else redrawPreview()
})
article.addEventListener('click', async event => {
  const button = (event.target as HTMLElement).closest<HTMLButtonElement>('[data-copy]')
  if (!button) return
  const value = previewData.snippets[Number(button.dataset.copy)]
  try {
    try { await navigator.clipboard.writeText(value) }
    catch {
      const temp = document.createElement('textarea'); temp.className = 'clipboard'; temp.value = value
      document.body.append(temp); temp.select()
      try { if (!document.execCommand('copy')) throw new Error('Copy failed') }
      finally { temp.remove(); button.focus({ preventScroll: true }) }
    }
    button.textContent = '已复制'; setTimeout(() => { button.textContent = '复制' }, 1200)
  } catch { say('无法访问剪贴板') }
})

async function openFile(file: File) {
  if (!/\.(?:md|markdown|txt)$/i.test(file.name)) { say('请选择 .md、.markdown 或 .txt 文件'); return }
  if (file.size > 5 * 1024 * 1024) { say('文件超过 5 MiB，未打开'); return }
  if (!allowDiscard()) return
  const request = ++openRequest, current = store, revision = store.revision
  try {
    const { doc, format } = decodeFile(file.name, await file.arrayBuffer())
    if (request !== openRequest || current !== store || revision !== store.revision) { say('编辑期间已取消打开'); return }
    mount(doc, format); say('已打开 ' + file.name)
  } catch { say('打开失败，请确认文件采用 UTF-8 编码') }
}
const allowDiscard = () => !store.dirty || window.confirm('当前文档有未保存修改，是否继续？')
ui.file.addEventListener('change', () => {
  const file = ui.file.files?.[0]; ui.file.value = ''; if (file) void openFile(file)
})
let dragDepth = 0
ui.root.addEventListener('dragenter', event => {
  if (embed) return
  if (event.dataTransfer?.types.includes('Files')) { event.preventDefault(); dragDepth++; ui.root.classList.add('drop-ready') }
})
ui.root.addEventListener('dragover', event => {
  if (embed) return
  if (event.dataTransfer?.types.includes('Files')) { event.preventDefault(); event.dataTransfer.dropEffect = 'copy' }
})
ui.root.addEventListener('dragleave', () => { if (embed) return; if (--dragDepth <= 0) { dragDepth = 0; ui.root.classList.remove('drop-ready') } })
ui.root.addEventListener('drop', event => {
  if (embed) return
  const file = event.dataTransfer?.files[0]
  dragDepth = 0; ui.root.classList.remove('drop-ready')
  if (file) { event.preventDefault(); void openFile(file) }
})
const bind = (id: string, run: () => void, chord?: string) => {
  commands.register(id, { run }); if (chord) keys.bind(chord, id)
}
for (const view of ['edit', 'split', 'preview'] as const) bind(view, () => setMode(view))
bind('outline', () => { collapsed = !collapsed; updateOutlineToggle() })
bind('theme', () => setTheme(theme === 'dark' ? 'light' : 'dark', true))
function updateWrap() {
  source.wrap = wraps ? 'soft' : 'off'
  ui.sourcePane.dataset.wrap = String(wraps)
  ui.button('wrap').setAttribute('aria-pressed', String(wraps))
  scheduleSourceLayout()
}
bind('wrap', () => { wraps = !wraps; updateWrap() })
ui.sourcePane.addEventListener('click', event => {
  if ((event.target as HTMLElement).closest('[data-command=wrap]')) commands.execute('wrap', undefined)
})
new ResizeObserver(scheduleSourceLayout).observe(source)
bind('open', () => { if (!embed) ui.file.click() }, embed ? undefined : 'mod+o')
bind('new', () => { if (!embed && allowDiscard()) { mount({ title: '未命名.md', text: '' }); if (mode === 'preview') setMode('split'); source.focus() } })
bind('sample', () => { if (!embed && allowDiscard()) { mount(sample); say('已载入示例') } })
bind('export-md', () => {
  if (embed) {
    if (parent !== window) parent.postMessage({ type: 'quickagent:md-save', text: store.doc.text }, location.origin)
    return
  }
  download(store.doc.title, 'md', encodeFile(store.doc.text, format)); store.markSaved(); say('已导出 Markdown')
}, 'mod+s')
bind('export-html', () => {
  const doc = store.doc
  say('正在导出 HTML…')
  void standaloneHtml(doc.title, adapter.analyze(doc), theme).then(html => { download(doc.title, 'html', html); say('已导出 HTML') }, () => say('HTML 导出失败'))
})
function history(back: boolean) {
  breakTyping()
  const changed = back ? store.undo() : store.redo()
  if (changed && store.selection && !ui.sourcePane.hidden && document.activeElement === source) setSelection(store.selection, true)
}
bind('undo', () => history(true), 'mod+z'); bind('redo', () => history(false), 'mod+shift+z'); keys.bind('mod+y', 'redo')
bind('search', showSearch, 'mod+f'); keys.bind('mod+h', 'search')
bind('close-search', closeSearch)
bind('previous', () => moveSearch(-1)); bind('next', () => moveSearch(1))
bind('replace', () => replaceSearch(false)); bind('replace-all', () => replaceSearch(true))
for (const [name, marker, chord] of [['bold', '**', 'mod+b'], ['italic', '*', 'mod+i'], ['strike', '~~', 'mod+shift+x']]) {
  bind(name, () => applyFormat(wrap(store.doc.text, selection(), marker)), chord)
}
bind('inline-code', () => applyFormat(inlineCode(store.doc.text, selection())), 'mod+`')
bind('link', () => {
  const sel = selection(), label = store.doc.text.slice(sel.start, sel.end) || '链接文字'
  const url = 'https://'
  applyFormat({ ops: [replace(sel.start, sel.end, '[' + label + '](' + url + ')')],
    selection: { start: sel.start + label.length + 3, end: sel.start + label.length + 3 + url.length } })
}, 'mod+k')
for (let n = 1; n <= 6; n++) bind('h' + n, () => applyFormat(prefixLines(store.doc.text, selection(), '#'.repeat(n) + ' ', /^#{1,6}[ \t]+/)), n <= 3 ? 'mod+' + n : undefined)
const listMarker = /^([ \t]*)(?:[-+*]|\d{1,9}[.)])[ \t]+(?:\[[ xX]\][ \t]+)?/
for (const [name, prefix] of [['list', '- '], ['ordered', '1. '], ['task', '- [ ] ']]) {
  bind(name, () => applyFormat(prefixLines(store.doc.text, selection(), prefix, listMarker)))
}
bind('code-block', () => {
  const sel = selection(), text = store.doc.text.slice(sel.start, sel.end)
  const fence = '`'.repeat(Math.max(3, ...Array.from(text.matchAll(/`+/g), x => x[0].length + 1)))
  applyFormat(insertBlock(store.doc.text, sel, fence + '\n' + text + '\n' + fence, fence.length + 1))
})
bind('table', () => applyFormat(insertBlock(store.doc.text, selection(), '| 列一 | 列二 |\n| --- | --- |\n| 内容 | 内容 |', 2)))

ui.header.addEventListener('pointerdown', event => {
  const button = (event.target as HTMLElement).closest('button')
  if (button?.closest('.formatbar') && button.dataset.command !== 'search') event.preventDefault()
})
ui.header.addEventListener('click', event => {
  const button = (event.target as HTMLElement).closest<HTMLButtonElement>('[data-command]')
  if (!button) return
  const id = button.dataset.command!
  commands.execute(id, undefined)
  const details = button.closest('details'); if (details) details.open = false
})
document.addEventListener('pointerdown', event => {
  for (const details of ui.header.querySelectorAll('details[open]')) if (!details.contains(event.target as Node)) details.removeAttribute('open')
})
document.addEventListener('keydown', event => {
  if (event.isComposing || composing) return
  if (event.target === ui.search || event.target === ui.replacement) {
    if ((event.ctrlKey || event.metaKey) && !['f', 'h', 's', 'o'].includes(event.key.toLowerCase())) return
  }
  if (event.target === source && !event.ctrlKey && !event.metaKey && !event.altKey) {
    if (event.key === 'Tab') { event.preventDefault(); applyFormat(indent(store.doc.text, selection(), event.shiftKey)); return }
    if (event.key === 'Enter' && !event.shiftKey) {
      const continued = continueList(store.doc.text, selection())
      if (continued) { event.preventDefault(); applyFormat(continued); return }
    }
    if (/^(?:Arrow|Home|End|Page)/.test(event.key)) breakTyping()
  }
  keys.handle(event, commands, undefined)
})
if (embed) {
  document.documentElement.dataset.embed = 'true'
  // Keep a single compact toolbar in embed mode: move Edit/Split/Preview switcher into formatbar.
  const modeGroup = ui.header.querySelector('.mode-group')
  const formatbar = ui.header.querySelector('.formatbar')
  if (modeGroup && formatbar) {
    formatbar.append(modeGroup)
  }
  collapsed = true
}
setTheme(theme); updateWrap(); updateOutlineToggle(); setMode('split')
if (embed) {
  const initialName = new URLSearchParams(location.search).get('name') || 'document.md'
  applyingExternal = true
  try { mount({ title: initialName, text: '' }) } finally { applyingExternal = false }
  window.addEventListener('message', event => {
    if (parent === window || event.source !== parent || event.origin !== location.origin) return
    const message = event.data
    if (message?.type === 'quickagent:md-set-content' && typeof message.text === 'string') {
      const nextTitle = typeof message.title === 'string' && message.title ? message.title : store.doc.title
      if (message.text !== store.doc.text || nextTitle !== store.doc.title) {
        applyingExternal = true
        try {
          mount({ title: nextTitle, text: message.text })
          if (message.markSaved !== false) { store.markSaved(); showStatus() }
        } finally {
          applyingExternal = false
        }
      } else if (message.markSaved === true) {
        store.markSaved(); showStatus()
      }
    } else if (message?.type === 'quickagent:md-mark-saved') {
      store.markSaved(); showStatus()
    }
  })
  if (parent !== window) parent.postMessage({ type: 'quickagent:md-ready' }, location.origin)
} else {
  mount(sample)
}
connectStudio({ kind: 'markdown', theme: setTheme, error: error => say(String(error)), async load(url, name, signal) {
  const file = await fetchStudioFile(url,name,signal)
  if (!signal.aborted) await openFile(file)
} })
