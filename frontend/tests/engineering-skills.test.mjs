import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import ts from 'typescript'

const source = await readFile(new URL('../src/engineeringSkills.ts', import.meta.url), 'utf8')
const { outputText } = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2024 } })
const { groupSkills, toggleId } = await import('data:text/javascript;base64,' + Buffer.from(outputText).toString('base64'))
const catalog = [
  {id:'site-condition-review',title:'现场条件核查',group:'现场与变更',description:'日志',mode:'现场核查',triggers:'施工条件变化'},
  {id:'owner-response',title:'业主审查意见回复',group:'审查与报审',description:'核对新稿',mode:'业主回复',triggers:'甲方意见'},
]

test('engineering menu searches title, alias and id', () => {
  for (const q of ['业主',' 甲方意见 ','OWNER']) assert.equal(groupSkills(catalog,q,[],[],false)[0][1][0].id,'owner-response')
  assert.deepEqual(groupSkills(catalog,'编写代码',[],[],false),[])
})
test('favorites appear only once and disabled items remain manageable', () => {
  const fav=['owner-response']
  const groups=groupSkills(catalog,'',fav,[],false)
  assert.deepEqual(groups.map(([k])=>k),['常用','现场与变更'])
  assert.equal(groupSkills(catalog,'',fav,fav,false).length,1)
  assert.equal(groupSkills(catalog,'',fav,fav,true).length,2)
})
test('multi-select preserves order and removal returns to auto', () => {
  const ids=toggleId(toggleId([],'owner-response'),'site-condition-review')
  assert.deepEqual(ids,['owner-response','site-condition-review'])
  assert.deepEqual(toggleId(toggleId(ids,ids[0]),ids[1]),[])
})
