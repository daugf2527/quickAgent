import { expect, it } from 'vitest'
import { EditorStore } from '@quick-editor/core'
import { WordDocumentAdapter as adapter, editable, formatRange, replacementOps } from '../src/adapter'
import { paragraph, textOf } from '../src/ast'
import { sampleDocument } from '../src/sample-doc'
import { apiPath } from '../src/api-client'
it('edits paragraphs and table cells transactionally, then restores exact runs on undo/redo', () => {
  const d = sampleDocument(), store = new EditorStore(adapter,d)
  const intro = editable(d,'intro')!; const bold = formatRange(intro.runs,0,3,{ italic:true })
  store.dispatch({ops:[{type:'runs',id:'intro',runs:bold},{type:'runs',id:'p11',runs:[{text:'新单元格'}]}]})
  expect(editable(store.doc,'intro')!.runs[0]).toEqual({text:'本项目',italic:true})
  expect(editable(store.doc,'p11')!.runs[0].text).toBe('新单元格')
  store.undo(); expect(store.doc).toEqual(d); expect(store.dirty).toBe(false)
  store.redo(); expect(editable(store.doc,'p11')!.runs[0].text).toBe('新单元格')
})
it('supports deletion/insertion and rejects a duplicated global block ID atomically', () => {
  const doc = sampleDocument(), store = new EditorStore(adapter,doc)
  store.dispatch({ops:[{type:'splice',index:0,remove:1,blocks:[paragraph('Start','fresh')]}]})
  expect(store.doc.blocks[0].id).toBe('fresh')
  expect(() => store.dispatch({ops:[{type:'title',title:'bad'},{type:'splice',index:0,remove:0,blocks:[paragraph('duplicate','r0')]}]})).toThrow('重复')
  expect(store.doc.title).toBe(doc.title); store.undo(); expect(store.doc).toEqual(doc)
})
it('finds case-sensitive literal punctuation and replaces across runs without erasing surrounding style', () => {
  const doc = sampleDocument(), s = new EditorStore(adapter,doc)
  s.dispatch({ops:[{type:'runs',id:'intro',runs:[{text:'prefix a[',bold:true},{text:'b] prefix A[b] suffix',italic:true}]}]})
  const hits = adapter.findMatches!(s.doc,'a[b]'); expect(hits).toHaveLength(2)
  expect(adapter.findMatches!(s.doc,'a[b]',{caseSensitive:true})).toHaveLength(1)
  s.dispatch({ops:replacementOps(s.doc,hits,'NEW')})
  const runs = editable(s.doc,'intro')!.runs; expect(textOf(runs)).toBe('prefix NEW prefix NEW suffix')
  expect(runs[0].bold).toBe(true); expect(runs.at(-1)!.italic).toBe(true)
})
it('uses the package owner for both QuickAgent page URL layouts and the Vite proxy otherwise', () => {
  expect(apiPath('docx/parse','/agent/skill-packages/word/pages/studio/index')).toBe('/agent/skill-packages/word/local-api/api/docx/parse')
  expect(apiPath('health','/agent/skill-packages/word/pages/studio/page/index.html')).toBe('/agent/skill-packages/word/local-api/api/health')
  expect(apiPath('health','/')).toBe('/api/health')
})

