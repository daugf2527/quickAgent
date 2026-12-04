import { describe, expect, it, vi } from 'vitest'
import { EditorStore, type DocumentAdapter } from '../src'
const plain: DocumentAdapter<string, number|string> = { kind: 'plain', apply(doc, ops) {
  const inverseOps: (number|string)[] = []
  for (const op of ops) {
    if (typeof op === 'string') { inverseOps.unshift(-op.length); doc += op }
    else { if (op >= 0 || -op > doc.length) throw new Error('invalid'); inverseOps.unshift(doc.slice(op)); doc = doc.slice(0, op) }
  }
  return { doc, inverseOps }
} }
describe('generic text store', () => {
  it('applies atomically, notifies, and rejects stale revisions', () => {
    const s = new EditorStore(plain, ''); const notify = vi.fn(); s.subscribe(notify)
    s.dispatch({ ops: ['a', 'b'], expectedRevision: 0 })
    expect(() => s.dispatch({ ops: ['c'], expectedRevision: 0 })).toThrow('Revision conflict')
    expect(() => s.dispatch({ ops: ['c', -9] })).toThrow('invalid')
    expect([s.doc, s.revision, s.dirty]).toEqual(['ab', 1, true]); expect(notify).toHaveBeenCalledTimes(1)
  })
  it('coalesces within time and key; undoes and redoes in order', () => {
    const s = new EditorStore(plain, '', 50)
    for (const [op, time] of [['a', 0], ['b', 40], ['c', 100]] as const) s.dispatch({ ops: [op], time, coalesceKey: 'typing' })
    s.undo(); expect(s.doc).toBe('ab'); s.undo(); expect([s.doc, s.dirty]).toEqual(['', false]); s.redo(); s.redo(); expect(s.doc).toBe('abc')
  })
  it('does not coalesce across savepoints or branches', () => {
    const s = new EditorStore(plain, '')
    s.dispatch({ ops: ['a'], coalesceKey: 'typing' }); s.markSaved(); s.dispatch({ ops: ['b'], coalesceKey: 'typing' })
    s.undo(); expect(s.dirty).toBe(false); s.dispatch({ ops: ['c'] }); expect(s.canRedo).toBe(false); s.undo(); expect(s.doc).toBe('a')
  })
})
