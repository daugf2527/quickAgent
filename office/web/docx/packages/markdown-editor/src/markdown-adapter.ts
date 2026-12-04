import { TextBufferAdapter, type TextDoc } from '@quick-editor/core'
import type { Heading, ListItem, Nodes, Parents, Root } from 'mdast'
import { unified } from 'unified'
import remarkParse from 'remark-parse'
import remarkGfm from 'remark-gfm'
import remarkMath from 'remark-math'

export interface OutlineItem { id: string; level: number; label: string; offset: number; line: number }
export interface Task { offset: number; checked: boolean }
const parser = unified().use(remarkParse).use(remarkGfm).use(remarkMath).freeze()
export function walk(node: Nodes, callback: (node: Nodes) => void) {
  callback(node)
  if ('children' in node) (node as Parents).children.forEach(child => walk(child, callback))
}
function plainText(node: Nodes): string {
  if (node.type === 'image' || node.type === 'imageReference') return node.alt ?? ''
  if ('value' in node && node.type !== 'html') return node.value
  return 'children' in node ? node.children.map(plainText).join('') : ''
}
function heading(node: Heading): OutlineItem | undefined {
  const start = node.position?.start
  return start?.offset === undefined ? undefined : { id: 'heading-' + start.offset, level: node.depth,
    label: plainText(node).trim() || '无标题', offset: start.offset, line: start.line - 1 }
}
function task(text: string, node: ListItem): Task | undefined {
  const start = node.position?.start.offset
  if (start === undefined || typeof node.checked !== 'boolean') return undefined
  const marker = /^(?:[-+*]|\d{1,9}[.)])[ \t]+\[([ xX])\]/.exec(text.slice(start))
  if (!marker) return undefined
  return { offset: start + marker[0].length - 2, checked: node.checked }
}
export interface MarkdownDocument { root: Root; outline: OutlineItem[]; tasks: Task[] }
export function analyzeMarkdown(text: string): MarkdownDocument {
  const root = parser.parse(text)
  const outline: OutlineItem[] = [], tasks: Task[] = []
  walk(root, node => {
    if (node.type === 'heading') {
      const item = heading(node)
      if (item) { outline.push(item); node.data = { ...node.data, hProperties: { id: item.id } } }
    } else if (node.type === 'listItem') {
      const item = task(text, node)
      if (item) { tasks.push(item); node.data = { ...node.data, hProperties: { dataTaskOffset: item.offset } } }
    }
  })
  return { root, outline, tasks }
}

const segments = new Intl.Segmenter('zh', { granularity: 'word' })
export class MarkdownAdapter extends TextBufferAdapter<OutlineItem> {
  override readonly kind = 'markdown'
  #cache = new WeakMap<TextDoc, MarkdownDocument>()
  analyze(doc: TextDoc) {
    let parsed = this.#cache.get(doc)
    if (!parsed) { parsed = analyzeMarkdown(doc.text); this.#cache.set(doc, parsed) }
    return parsed
  }
  extractOutline(doc: TextDoc) { return this.analyze(doc).outline }
  stats(doc: TextDoc) {
    const visible: string[] = []
    walk(this.analyze(doc).root, node => {
      if (node.type === 'text' || node.type === 'inlineCode') visible.push(node.value)
      else if (node.type === 'image' && node.alt) visible.push(node.alt)
    })
    const words = [...segments.segment(visible.join(' '))].filter(segment => segment.isWordLike).length
    return { words, minutes: words ? Math.ceil(words / 220) : 0, characters: [...doc.text].length }
  }
}
