import { describe, expect, it } from 'vitest'
import { EditorStore, TextBufferAdapter, TextLineIndex, findMatches, lineColToOffset, offsetToLineCol, replaceAllOp } from '../src'
import type { TextReplaceOp } from '../src'
const adapter = new TextBufferAdapter()
const doc = { title: 'Plain source', text: 'a😀b\r\nnext\n' }
const op = (start: number, end: number, text: string): TextReplaceOp => ({ type: 'replace', start, end, text })

describe('plain UTF-16 text', () => {
  it('atomically inserts, deletes and replaces, and generates inverses in reverse order', () => {
    const frozen = Object.freeze(doc)
    const { doc: next, inverseOps } = adapter.apply(frozen, [op(0, 1, 'XX'), op(4, 5, ''), op(4, 4, '!')])
    expect(next).toEqual({ ...doc, text: 'XX😀!\r\nnext\n' })
    expect(adapter.apply(next, inverseOps).doc).toEqual(doc)
    expect(() => adapter.apply(frozen, [op(0, 0, '!'), op(2, 1, '')])).toThrow(RangeError)
    expect(frozen.text).toBe('a😀b\r\nnext\n')
    expect(adapter.apply(doc, [op(0, 1, 'a')]).doc).toBe(doc)
  })
  it('counts UTF-16 columns, mixed EOLs, trailing lines and clamps coordinates', () => {
    expect(offsetToLineCol(doc.text, 3)).toEqual({ line: 0, col: 3 })
    expect(offsetToLineCol(doc.text, 5)).toEqual({ line: 0, col: 4 })
    expect(lineColToOffset(doc.text, 1, 2)).toBe(8)
    expect(lineColToOffset(doc.text, 0, 100)).toBe(4)
    const index = new TextLineIndex('a\rb\r\nc\n')
    expect(index.lineCount).toBe(4)
    expect(index.offsetToLineCol(500)).toEqual({ line: 3, col: 0 })
    expect(index.lineColToOffset(-2, -1)).toBe(0)
  })
  it('maps caret and range boundaries across sequential edits', () => {
    expect(adapter.mapSelection({ start: 1, end: 1 }, [op(1, 1, '😀')])).toEqual({ start: 3, end: 3 })
    expect(adapter.mapSelection({ start: 2, end: 4 }, [op(1, 3, 'A'), op(3, 3, 'Z')])).toEqual({ start: 1, end: 4 })
    expect(adapter.mapSelection({ start: 3, end: 4 }, [op(1, 5, '')])).toEqual({ start: 1, end: 1 })
  })
  it('restores exact selections when undoing and redoing a grouped transaction', () => {
    const store = new EditorStore(adapter, { text: 'abcd', title: 'x' })
    store.setSelection({ start: 1, end: 3 })
    store.dispatch({ ops: [op(1, 3, 'X')], coalesceKey: 'typing', time: 0, selectionAfter: { start: 2, end: 2 } })
    store.dispatch({ ops: [op(2, 2, 'Y')], coalesceKey: 'typing', time: 1 })
    expect(store.selection).toEqual({ start: 3, end: 3 })
    store.undo(); expect(store.doc.text).toBe('abcd'); expect(store.selection).toEqual({ start: 1, end: 3 })
    store.redo(); expect(store.doc.text).toBe('aXYd'); expect(store.selection).toEqual({ start: 3, end: 3 })
  })
  it('finds case-insensitive literals without altering source offsets and replaces in one transaction', () => {
    const buffer = { text: 'İ😀 A.B a.b Axb', title: '' }
    expect(findMatches(buffer, 'a.b').map(({ start, end }) => [start, end])).toEqual([[4, 7], [8, 11]])
    expect(findMatches(buffer, 'a.b', { caseSensitive: true })).toHaveLength(1)
    expect(findMatches(buffer, '')).toEqual([])
    expect(adapter.apply(buffer, replaceAllOp(buffer, 'a.b', '$&$1')).doc.text).toBe('İ😀 $&$1 $&$1 Axb')
  })
})
