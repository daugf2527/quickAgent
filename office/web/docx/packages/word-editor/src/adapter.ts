import type { DocumentAdapter, Match, SelectionRange } from '@quick-editor/core'
import { type Block, type TextBlock, type DocxDocument, type Media, type TextRun, isText, textBlocks, textOf } from './ast'
export type WordOp =
  | { type: 'splice'; index: number; remove: number; blocks: Block[] }
  | { type: 'block'; block: Block }
  | { type: 'runs'; id: string; runs: TextRun[] }
  | { type: 'title'; title: string }
  | { type: 'media'; id: string; media?: Media }
export interface OutlineItem { id: string; level: number; text: string }
function required<T>(value: T | undefined, message: string): T { if (value === undefined) throw new Error(message); return value }
export function editable(doc: DocxDocument, id: string) { return [...textBlocks(doc)].find(b => b.id === id) }
function putRuns(blocks: Block[], op: Extract<WordOp, {type:'runs'}>): [Block[], WordOp] {
  let old: TextBlock | undefined
  const change = <T extends TextBlock>(p: T): T => {
    if (p.id !== op.id) return p
    old = p; return { ...p, runs: op.runs }
  }
  const next = blocks.map(b => {
    if (isText(b)) return change(b)
    if (b.type !== 'table' || !b.rows.some(r => r.cells.some(c => c.blocks.some(p => p.id === op.id)))) return b
    return { ...b, rows: b.rows.map(r => ({ ...r, cells: r.cells.map(c => ({ ...c, blocks: c.blocks.map(change) })) })) }
  })
  return [next, { type: 'runs', id: op.id, runs: required<TextBlock>(old, '找不到文字块').runs }]
}
function validate(doc: DocxDocument) {
  const seen = new Set<string>()
  const add = (id: string) => { if (!id || seen.has(id)) throw new Error('无效或重复的文档 ID：' + id); seen.add(id) }
  for (const b of doc.blocks) {
    add(b.id)
    if (b.type === 'image' && !Object.hasOwn(doc.media, b.mediaId)) throw new Error('找不到图片资源')
    if (b.type !== 'table') continue
    if (!b.rows.length) throw new Error('表格必须至少有一行')
    for (const r of b.rows) {
      add(r.id); if (!r.cells.length) throw new Error('表格行必须至少有一列')
      for (const c of r.cells) { add(c.id); if (!c.blocks.length) throw new Error('单元格不能为空'); c.blocks.forEach(p => add(p.id)) }
    }
  }
}
export const WordDocumentAdapter: DocumentAdapter<DocxDocument, WordOp, SelectionRange, OutlineItem> = {
  kind: 'word-docx',
  apply(doc, ops) {
    if (!ops.length) return { doc, inverseOps: [] }
    const next = { ...doc }
    const inverseOps: WordOp[] = []
    for (const op of ops) {
      switch (op.type) {
        case 'splice': {
          if (!Number.isSafeInteger(op.index) || !Number.isSafeInteger(op.remove) || op.index < 0 || op.remove < 0 || op.index + op.remove > next.blocks.length) throw new Error('文档块范围无效')
          next.blocks = [...next.blocks]; const removed = next.blocks.splice(op.index, op.remove, ...op.blocks)
          inverseOps.push({ type: 'splice', index: op.index, remove: op.blocks.length, blocks: removed }); break
        }
        case 'block': {
          const i = next.blocks.findIndex(x => x.id === op.block.id)
          if (i < 0) throw new Error('找不到文档块')
          next.blocks = [...next.blocks]; inverseOps.push({ type: 'block', block: next.blocks[i] }); next.blocks[i] = op.block; break
        }
        case 'runs': {
          const [blocks, undo] = putRuns(next.blocks, op); next.blocks = blocks; inverseOps.push(undo); break
        }
        case 'title': inverseOps.push({ type: 'title', title: next.title }); next.title = op.title; break
        case 'media': {
          inverseOps.push({ type: 'media', id: op.id, media: Object.hasOwn(next.media, op.id) ? next.media[op.id] : undefined })
          next.media = { ...next.media }; if (op.media) Object.defineProperty(next.media, op.id, { value: op.media, enumerable: true, configurable: true }); else delete next.media[op.id]
          break
        }
      }
    }
    validate(next); return { doc: next, inverseOps: inverseOps.reverse() }
  },
  extractOutline(doc) { return doc.blocks.flatMap(b => b.type === 'heading' ? [{ id: b.id, level: b.level, text: textOf(b.runs) || '空标题' }] : []) },
  stats(doc) {
    const blocks = [...textBlocks(doc)]
    const text = blocks.map(b => textOf(b.runs)).join('\n')
    const words = [...text.matchAll(/\p{Script=Han}|(?:(?!\p{Script=Han})[\p{L}\p{N}])+/gu)].length
    return { words, paragraphs: blocks.length, tables: doc.blocks.filter(b => b.type === 'table').length }
  },
  findMatches(doc, query, options) {
    if (!query) return []
    const literal = new RegExp(query.replace(/[.*+?^{}()|$[\]\\]/g, '\\$&'), options?.caseSensitive ? 'gu' : 'giu')
    return [...textBlocks(doc)].flatMap(b => [...textOf(b.runs).matchAll(literal)].map(m => ({ id: b.id, start: m.index, end: m.index + m[0].length })))
  },
}
export function runSlices(runs: readonly TextRun[], start: number, end: number): TextRun[] {
  let offset = 0
  return runs.flatMap(r => {
    const left = Math.max(0, start - offset), right = Math.min(r.text.length, end - offset)
    offset += r.text.length
    return right > left ? [{ ...r, text: r.text.slice(left, right) }] : []
  })
}
export function styleAt(runs: readonly TextRun[], offset: number): Partial<TextRun> {
  let at = 0
  for (const r of runs) { at += r.text.length; if (at >= offset) { const { text: _, ...style } = r; return style } }
  return {}
}
export function replaceRange(runs: readonly TextRun[], start: number, end: number, value: string, style?: Partial<TextRun>): TextRun[] {
  return [...runSlices(runs,0,start), ...(value ? [{ ...styleAt(runs, start + (end > start ? 1 : 0)), ...style, text: value }] : []), ...runSlices(runs,end,Infinity)]
}
export function formatRange(runs: readonly TextRun[], start: number, end: number, style: Partial<TextRun>): TextRun[] {
  return [...runSlices(runs,0,start),...runSlices(runs,start,end).map(run => ({ ...run, ...style, text: run.text })),...runSlices(runs,end,Infinity)]
}
export function replacementOps(doc: DocxDocument, matches: readonly Match[], value: string): WordOp[] {
  const byId = new Map<string, Match[]>()
  for (const m of matches) { const entries = byId.get(m.id) ?? []; entries.push(m); byId.set(m.id, entries) }
  const ops: WordOp[] = []
  for (const [id, entries] of byId) {
    let runs = required(editable(doc,id),'找不到匹配的文字块').runs
    for (const m of entries.sort((a,b) => b.start-a.start)) runs = replaceRange(runs,m.start,m.end,value)
    ops.push({ type: 'runs', id, runs })
  }
  return ops
}

