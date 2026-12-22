import { expect, test, vi } from 'vitest'
import { makeRow, paragraph } from '../src/ast'

test('initializes blank paragraphs and table cells on HTTP without randomUUID', () => {
  vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) })
  try {
    const first = paragraph()
    const row = makeRow(3)
    const keys = [first.id, row.id, ...row.cells.flatMap(cell => [cell.id, cell.blocks[0]!.id])]
    expect(new Set(keys).size).toBe(keys.length)
    expect(keys.every(key => key.startsWith('b_'))).toBe(true)
  } finally { vi.unstubAllGlobals() }
})
