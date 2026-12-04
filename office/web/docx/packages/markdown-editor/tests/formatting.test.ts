import { describe, expect, it } from 'vitest'
import { EditorStore } from '@quick-editor/core'
import { MarkdownAdapter } from '../src/markdown-adapter'
import { continueList, indent, prefixLines, toggleTask, wrap, type FormatEdit } from '../src/formatting'
const adapter = new MarkdownAdapter()
const sel = (start: number, end = start) => ({ start, end })
const apply = (text: string, edit: FormatEdit) => adapter.apply({ title: 'test', text }, edit.ops).doc.text

describe('Markdown formatting transactions', () => {
  it('wraps a selection and unwraps both the inner and the full marker selection', () => {
    const edit = wrap('start text end', sel(6, 10), '**')
    expect(apply('start text end', edit)).toBe('start **text** end')
    expect(edit.selection).toEqual(sel(8, 12))
    expect(apply('start **text** end', wrap('start **text** end', edit.selection, '**'))).toBe('start text end')
    expect(apply('**text**', wrap('**text**', sel(0, 8), '**'))).toBe('text')
  })
  it('continues nested tasks, increments ordered lists and exits empty list items', () => {
    for (const [text, result] of [['  - [x] task', '  - [x] task\n  - [ ] '], ['9) item', '9) item\n10) '], ['- [ ] ', ''], ['- ', '']]) {
      expect(apply(text, continueList(text, sel(text.length))!)).toBe(result)
    }
    expect(continueList('plain', sel(5))).toBeUndefined()
  })
  it('indents and unindents all selected lines except the next untouched line', () => {
    const text = 'one\ntwo\nthree'
    const edit = indent(text, sel(0, 8)), indented = apply(text, edit)
    expect(indented).toBe('  one\n  two\nthree')
    expect(apply(indented, indent(indented, edit.selection, true))).toBe(text)
    expect(apply('### title', prefixLines('### title', sel(9), '# ', /^#{1,6} /))).toBe('# title')
  })
  it('edits just the parsed marker and task changes undo/redo exactly', () => {
    const text = '- [ ] repeated\n- [X] repeated'
    const store = new EditorStore(adapter, { text, title: 'test' })
    const op = toggleTask(text, adapter.analyze(store.doc).tasks[1].offset, false)!
    store.dispatch({ ops: [op] })
    expect(store.doc.text).toBe('- [ ] repeated\n- [ ] repeated')
    store.undo(); expect(store.doc.text).toBe(text)
    store.redo(); expect(store.doc.text).toBe('- [ ] repeated\n- [ ] repeated')
    expect(toggleTask(text, 0, true)).toBeUndefined()
  })
})
