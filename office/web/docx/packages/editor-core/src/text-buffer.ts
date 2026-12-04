import type { DocumentAdapter, Match, SearchOptions } from './adapter'

export interface TextDoc { readonly text: string; readonly title: string }
export interface TextReplaceOp { readonly type: 'replace'; readonly start: number; readonly end: number; readonly text: string }
export interface TextSelection { readonly start: number; readonly end: number }
export const TEXT_ID = 'text'

// Offsets and columns are UTF-16 code units. Lines/columns are zero-based;
// CRLF is one line break, with its two code units mapped to the same end column.
export class TextLineIndex {
  readonly #starts = [0]
  readonly #ends: number[] = []
  constructor(readonly text: string) {
    for (const match of text.matchAll(/\r\n|\r|\n/g)) {
      this.#ends.push(match.index)
      this.#starts.push(match.index + match[0].length)
    }
    this.#ends.push(text.length)
  }
  get lineCount() { return this.#starts.length }
  offsetToLineCol(offset: number) {
    offset = clampIndex(offset, this.text.length)
    let lo = 0, hi = this.#starts.length
    while (lo + 1 < hi) {
      const mid = (lo + hi) >>> 1
      if (this.#starts[mid] <= offset) lo = mid
      else hi = mid
    }
    return { line: lo, col: Math.min(offset, this.#ends[lo]) - this.#starts[lo] }
  }
  lineColToOffset(line: number, col: number) {
    line = clampIndex(line, this.#starts.length - 1)
    return this.#starts[line] + clampIndex(col, this.#ends[line] - this.#starts[line])
  }
}
function clampIndex(value: number, max: number) {
  return Math.min(max, Math.max(0, Math.trunc(value) || 0))
}
export function offsetToLineCol(text: string, offset: number) { return new TextLineIndex(text).offsetToLineCol(offset) }
export function lineColToOffset(text: string, line: number, col: number) { return new TextLineIndex(text).lineColToOffset(line, col) }

export function findMatches(doc: TextDoc, query: string, options?: SearchOptions): Match[] {
  if (!query) return []
  const literal = query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  return Array.from(doc.text.matchAll(new RegExp(literal, options?.caseSensitive ? 'gu' : 'giu')),
    match => ({ id: TEXT_ID, start: match.index, end: match.index + match[0].length }))
}

// Reverse order keeps all offsets relative to the original document.
export function replaceAllOp(doc: TextDoc, query: string, replacement: string, options?: SearchOptions): TextReplaceOp[] {
  return findMatches(doc, query, options).reverse().map(({ start, end }) => ({ type: 'replace', start, end, text: replacement }))
}

export class TextBufferAdapter<OutlineItem = never> implements DocumentAdapter<TextDoc, TextReplaceOp, TextSelection, OutlineItem> {
  readonly kind: string = 'text'
  apply(doc: TextDoc, ops: readonly TextReplaceOp[]) {
    let text = doc.text
    const inverseOps: TextReplaceOp[] = []
    for (const op of ops) {
      const { start, end } = op
      if (op.type !== 'replace' || !Number.isInteger(start) || !Number.isInteger(end) || start < 0 || start > end || end > text.length || typeof op.text !== 'string') {
        throw new RangeError('Invalid text replacement')
      }
      const previous = text.slice(start, end)
      if (previous === op.text) continue
      inverseOps.push({ type: 'replace', start, end: start + op.text.length, text: previous })
      text = text.slice(0, start) + op.text + text.slice(end)
    }
    // Even if the final text is unchanged, operations may have changed intermediate ranges.
    return text === doc.text ? { doc, inverseOps: [] } : { doc: { ...doc, text }, inverseOps: inverseOps.reverse() }
  }
  mapSelection(selection: TextSelection, ops: readonly TextReplaceOp[]): TextSelection {
    let { start, end } = selection
    for (const op of ops) {
      const map = (offset: number, right: boolean) => {
        if (offset < op.start || (offset === op.start && !right)) return offset
        if (offset >= op.end) return offset + op.start + op.text.length - op.end
        return right ? op.start + op.text.length : op.start
      }
      if (start === end) start = end = map(start, true)
      else { start = map(start, false); end = map(end, true) }
    }
    return { start, end }
  }
  findMatches = findMatches
}
