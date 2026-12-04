import type { Match } from '@quick-editor/core'
import type { DocxDocument, TextBlock, TextRun } from '../ast'
import { isText } from '../ast'
export interface RangeInBlock { id: string; start: number; end: number }
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, klass?: string) => {
  const node = document.createElement(tag); if (klass) node.className = klass; return node
}
export class WordSurface {
  readonly stage = el('div','paper-stage')
  #pages = el('div','pages')
  #editables = new Map<string, HTMLElement>()
  #zoom = 100
  constructor(readonly canvas: HTMLElement, readonly readOnly = false) { this.stage.append(this.#pages); canvas.append(this.stage) }
  zoom(value: number) { this.#zoom = value; this.stage.style.setProperty('--zoom', String(value/100)); }
  render(doc: DocxDocument) {
    this.#editables.clear(); this.#pages.replaceChildren()
    const createPage = () => { const p = el('article','paper'); p.setAttribute('aria-label', '文档纸张'); this.#pages.append(p); return p }
    const width = doc.page.widthMm * 96/25.4, height = doc.page.heightMm * 96/25.4
    this.#pages.style.setProperty('--page-w', width + 'px'); this.#pages.style.setProperty('--page-h', height + 'px')
    for (const [side, mm] of Object.entries(doc.page.marginsMm)) this.#pages.style.setProperty('--page-' + side, Math.max(mm/25.4*96,0) + 'px')
    this.zoom(this.#zoom)
    let paper = createPage(), count: number[] = []
    for (const b of doc.blocks) {
      if (b.type !== 'list_item') count = []
      if (isText(b)) {
        const editor = this.#text(b)
        if (b.type === 'list_item') {
          const row = el('div','list-row'); row.style.paddingInlineStart = b.level * 22 + 'px'; row.dataset.block = b.id
          const mark = el('span','list-marker'); mark.setAttribute('aria-hidden','true')
          count.length = Math.min(count.length, b.level + 1)
          if (b.ordered) { count[b.level] = (count[b.level] ?? 0) + 1; mark.textContent = count[b.level] + '.' }
          else { count[b.level] = 0; mark.textContent = '•' }
          row.append(mark,editor); paper.append(row)
        } else { editor.dataset.block = b.id; paper.append(editor) }
      } else if (b.type === 'page_break') {
        const breakLine = el('div','page-break'); breakLine.dataset.block = b.id; paper.append(breakLine); paper = createPage()
      } else if (b.type === 'table') {
        const wrap = el('div','table-wrap'); wrap.dataset.block = b.id
        const t = el('table'); t.setAttribute('aria-label','文档表格'); const body = t.createTBody()
        for (const [ri,r] of b.rows.entries()) {
          const row = body.insertRow()
          for (const [ci,c] of r.cells.entries()) {
            const cell = row.insertCell(); cell.dataset.row = String(ri); cell.dataset.col = String(ci)
            for (const p of c.blocks) cell.append(this.#text(p, '表格第 ' + (ri+1) + ' 行第 ' + (ci+1) + ' 列'))
          }
        }
        wrap.append(t); paper.append(wrap)
      } else {
        const figure = el('figure'); figure.tabIndex = 0; figure.dataset.block = b.id
        const img = el('img'), media = Object.hasOwn(doc.media,b.mediaId) ? doc.media[b.mediaId] : undefined
        if (media && /^image\/(?:png|jpeg|gif|bmp|webp|tiff)$/i.test(media.mime) && /^[A-Za-z0-9+/=]+$/.test(media.dataBase64)) img.src = 'data:' + media.mime + ';base64,' + media.dataBase64
        img.alt = b.alt; img.width = Math.round(b.widthPx); img.height = Math.round(b.heightPx); figure.append(img); paper.append(figure)
      }
    }
  }
  #text(b: TextBlock, label?: string) {
    const tag = b.type === 'heading' ? (['h1','h2','h3'] as const)[b.level-1] : 'p'
    const text = el(tag, 'editable'); text.contentEditable = this.readOnly ? 'false' : 'plaintext-only'; text.spellcheck = false
    text.dataset.edit = b.id; text.setAttribute('aria-label', label ?? (b.type === 'heading' ? '标题 ' + b.level : b.type === 'list_item' ? '列表项' : '正文段落'))
    if ('align' in b) text.style.textAlign = b.align
    this.#editables.set(b.id, text); this.renderRuns(text,b.runs); return text
  }
  renderRuns(node: HTMLElement, runs: readonly TextRun[]) {
    const spans: HTMLElement[] = runs.map(run => {
      const span = el('span'); span.textContent = run.text
      if (run.bold !== undefined) span.style.fontWeight = run.bold ? '700' : '400'
      if (run.italic) span.style.fontStyle = 'italic'
      if (run.underline || run.strike) span.style.textDecorationLine = [run.underline ? 'underline' : '', run.strike ? 'line-through' : ''].filter(Boolean).join(' ')
      if (run.color) span.style.color = run.color
      if (run.fontSizePt) span.style.fontSize = run.fontSizePt + 'pt'
      if (run.fontFamily) span.style.fontFamily = JSON.stringify(run.fontFamily)
      return span
    })
    if (!spans.length || runs.every(r => !r.text)) spans.push(el('br'))
    node.replaceChildren(...spans)
  }
  target(id: string) { return this.#editables.get(id) }
  selection(): RangeInBlock | undefined {
    const sel = window.getSelection(); if (!sel?.rangeCount) return
    const range = sel.getRangeAt(0)
    const base = range.startContainer instanceof HTMLElement ? range.startContainer : range.startContainer.parentElement
    const editor = base?.closest<HTMLElement>('[data-edit]')
    if (!editor?.dataset.edit || !this.canvas.contains(editor) || !editor.contains(range.endContainer)) return
    const prefix = document.createRange(); prefix.selectNodeContents(editor)
    prefix.setEnd(range.startContainer,range.startOffset); const start = prefix.toString().length
    prefix.setEnd(range.endContainer,range.endOffset)
    return { id: editor.dataset.edit, start, end: prefix.toString().length }
  }
  #range(selection: RangeInBlock) {
    const target = this.target(selection.id); if (!target) return
    const range = document.createRange()
    const point = (offset: number): [Node,number] => {
      const walker = document.createTreeWalker(target, NodeFilter.SHOW_TEXT)
      let t: Node | null; let last: Node | null = null
      while ((t=walker.nextNode())) {
        const length = t.textContent?.length ?? 0
        if (offset <= length) return [t,Math.max(offset,0)]
        last = t; offset -= length
      }
      return last ? [last,last.textContent?.length ?? 0] : [target,0]
    }
    range.setStart(...point(selection.start)); range.setEnd(...point(selection.end)); return range
  }
  restore(selection: RangeInBlock) {
    const range = this.#range(selection), root = this.target(selection.id)
    if (!root || !range) return
    root.focus({preventScroll:true}); const sel = window.getSelection(); sel?.removeAllRanges(); sel?.addRange(range)
  }
  show(id: string, behavior: ScrollBehavior = 'smooth') { this.target(id)?.scrollIntoView({block:'center',behavior}) }
  highlight(matches: readonly Match[], current?: Match) {
    if (!CSS.highlights || !window.Highlight) return
    const ranges = matches.filter(m => m !== current).flatMap(m => this.#range(m) ?? [])
    CSS.highlights.set('word-find',new Highlight(...ranges))
    const selected = current && this.#range(current)
    if (selected) CSS.highlights.set('word-active-find',new Highlight(selected)); else CSS.highlights.delete('word-active-find')
  }
}

