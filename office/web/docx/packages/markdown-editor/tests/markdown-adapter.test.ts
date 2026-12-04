import { describe, expect, it } from 'vitest'
import { MarkdownAdapter, analyzeMarkdown } from '../src/markdown-adapter'
const adapter = new MarkdownAdapter()
describe('Markdown source positions', () => {
  it('extracts H1–H6 without headings inside nested, tilde or longer fenced code blocks', () => {
    const text = ['# One', '', '````js', '```', '# hidden', '````', '', '> ~~~js', '> ## hidden', '> ~~~', '', '## **Two**', '###### Six'].join('\n')
    const outline = adapter.extractOutline({ text, title: '' })
    expect(outline.map(x => [x.level, x.label, x.line])).toEqual([[1, 'One', 0], [2, 'Two', 11], [6, 'Six', 12]])
    for (const item of outline) expect(text.slice(item.offset)).toMatch(/^#+ /)
  })
  it('maps quoted and nested tasks individually, ignoring bracket text and ordinary lists', () => {
    const text = '> - [X] 相同\n>   - [ ] 相同\n\n2. [x] ordered\n\n- literal [ ]'
    const tasks = analyzeMarkdown(text).tasks
    expect(tasks.map(task => [text[task.offset], task.checked])).toEqual([['X', true], [' ', false], ['x', true]])
    expect(new Set(tasks.map(t => t.offset)).size).toBe(3)
  })
  it('uses word segments rather than markup, counts Unicode characters and estimates reading time', () => {
    expect(adapter.stats({ title: '', text: '' })).toEqual({ words: 0, minutes: 0, characters: 0 })
    const text = '# hello **world** 😀\n\n' + 'repeat '.repeat(221)
    expect(adapter.stats({ title: '', text })).toEqual({ words: 223, minutes: 2, characters: [...text].length })
    expect(adapter.stats({ title: '', text: '# 中文观测' }).words).toBeGreaterThan(1)
  })
})
