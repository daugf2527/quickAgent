import { TextLineIndex, type TextReplaceOp, type TextSelection } from '@quick-editor/core'
export interface FormatEdit { ops: TextReplaceOp[]; selection: TextSelection }
export const replace = (start: number, end: number, text: string): TextReplaceOp => ({ type: 'replace', start, end, text })
const range = (start: number, end = start) => ({ start, end })
const single = (start: number, end: number, text: string, selection: TextSelection): FormatEdit =>
  ({ ops: [replace(start, end, text)], selection })

export function wrap(text: string, { start, end }: TextSelection, before: string, after = before): FormatEdit {
  const value = text.slice(start, end)
  if (value.length >= before.length + after.length && value.startsWith(before) && value.endsWith(after)) {
    const inner = value.slice(before.length, value.length - after.length)
    return single(start, end, inner, range(start, start + inner.length))
  }
  if (start >= before.length && text.slice(start - before.length, start) === before && text.slice(end, end + after.length) === after) {
    return single(start - before.length, end + after.length, value, range(start - before.length, end - before.length))
  }
  return single(start, end, before + value + after, range(start + before.length, end + before.length))
}

function linesOf(text: string, selection: TextSelection) {
  const index = new TextLineIndex(text)
  const first = index.offsetToLineCol(selection.start).line
  const last = index.offsetToLineCol(Math.max(selection.start, selection.end - 1)).line
  return { start: index.lineColToOffset(first, 0), end: index.lineColToOffset(last, Infinity) }
}
export function prefixLines(text: string, selection: TextSelection, prefix: string, existing: RegExp) {
  const { start, end } = linesOf(text, selection)
  const lines = text.slice(start, end).split('\n')
  const remove = lines.every(line => line.startsWith(prefix))
  const out = lines.map(line => {
    const body = line.replace(existing, '')
    return remove ? body : prefix + body
  }).join('\n')
  const caret = Math.max(start, Math.min(start + out.length, selection.start + out.split('\n')[0].length - lines[0].length))
  return single(start, end, out, selection.start === selection.end ? range(caret) : range(start, start + out.length))
}

export function indent(text: string, selection: TextSelection, backwards = false): FormatEdit {
  if (!backwards && selection.start === selection.end) return single(selection.start, selection.end, '  ', range(selection.start + 2))
  const { start, end } = linesOf(text, selection)
  const lines = text.slice(start, end).split('\n')
  const edited = lines.map(line => backwards ? line.replace(/^(?:\t| {1,2})/, '') : '  ' + line)
  const delta = edited[0].length - lines[0].length
  const out = edited.join('\n')
  return single(start, end, out, selection.start === selection.end ? range(Math.max(start, selection.start + delta)) : range(start, start + out.length))
}

export function continueList(text: string, { start, end }: TextSelection): FormatEdit | undefined {
  const { start: lineStart, end: lineEnd } = linesOf(text, range(start))
  const line = text.slice(lineStart, lineEnd)
  const item = /^([ \t]*)([-+*]|\d{1,9}[.)])([ \t]+)(?:\[([xX ])\]([ \t]+|$))?/.exec(line)
  if (!item || start < lineStart + item[0].length || end > lineEnd) return
  if (!line.slice(item[0].length).trim()) return single(lineStart, lineEnd, '', range(lineStart))
  const marker = /^\d/.test(item[2]) ? String(Number(item[2].slice(0, -1)) + 1) + item[2].slice(-1) : item[2]
  const prefix = '\n' + item[1] + marker + item[3] + (item[4] === undefined ? '' : '[ ] ')
  return single(start, end, prefix, range(start + prefix.length))
}

export function toggleTask(text: string, offset: number, checked: boolean): TextReplaceOp | undefined {
  if (!Number.isInteger(offset) || offset < 1 || !/^\[[ xX]\]$/.test(text.slice(offset - 1, offset + 2))) return
  return replace(offset, offset + 1, checked ? 'x' : ' ')
}

export function insertBlock(text: string, selection: TextSelection, block: string, caret: number): FormatEdit {
  const { start, end } = selection
  const before = text.slice(0, start), after = text.slice(end)
  const lead = !before || before.endsWith('\n\n') ? '' : before.endsWith('\n') ? '\n' : '\n\n'
  const tail = !after || after.startsWith('\n\n') ? '\n' : after.startsWith('\n') ? '\n' : '\n\n'
  return single(start, end, lead + block + tail, range(start + lead.length + caret))
}

export function inlineCode(text: string, selection: TextSelection): FormatEdit {
  const value = text.slice(selection.start, selection.end)
  const touching = /`+$/.exec(text.slice(0, selection.start))?.[0]
  if (touching && !value.startsWith('`') && text.slice(selection.end).startsWith(touching)) return wrap(text, selection, touching)
  const size = Math.max(0, ...Array.from(value.matchAll(/`+/g), match => match[0].length)) + 1
  const fence = '`'.repeat(size)
  const pad = value.startsWith('`') || value.endsWith('`') ? ' ' : ''
  return wrap(text, selection, fence + pad, pad + fence)
}
