// Run against the isolated engineering fixture with the seven demo files.
import assert from 'node:assert/strict'
import {writeFile,unlink} from 'node:fs/promises'
import {join} from 'node:path'

const base=new URL(process.env.ARCHIVE_TEST_URL)
const root=process.env.REVIEW_FIXTURE
assert.equal(base.hostname,'127.0.0.1')
assert.ok(root?.endsWith('/review-isolated/workspace'))
async function call(name,args) {
  const url=new URL('skill-packages/eng-14ju/tools/'+encodeURIComponent(name),base)
  const r=await fetch(url,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(args)})
  const body=await r.json()
  assert.equal(r.status,200,body.error)
  assert.equal(body.professionalApproval,false)
  return body
}
const inspect=(mode,extra={})=>call('工程核查',{mode,...extra})
const scan=()=>call('更新资料索引',{})
const archive=(await scan()).archive
assert.ok(archive.file_count>=7)
for(const mode of ['资料盘点','图算核对','依据追溯','变更复核','方案编审','现场核查']){
  const result=await inspect(mode)
  assert.equal(result.mode,mode)
  assert.ok(result.skill.length>100)
  assert.equal(result.archive.file_count,archive.file_count)
}
const east=archive.groups.find(g=>g.part==='东区'&&g.parameter==='通道净宽')
const eastOnly=await inspect('变更复核',{query:'东区'})
assert.deepEqual(eastOnly.archive.groups.map(g=>g.part),['东区'])
assert.equal(east.different_values,true)
assert.deepEqual(east.uses.filter(u=>u.kind==='计算书').map(u=>u.excerpt.value),['4'])
const cells=(await inspect('图算核对',{path:'工程资料/计算书.xlsx'})).rows
assert.ok(cells.some(c=>c.locator==='输入!A3'&&c.quote==='西区'))
assert.ok(cells.some(c=>c.locator==='输入!B3'&&c.quote==='4.3'))
for(const path of ['施工方案.docx','施工方案.pdf','图纸/变更.dxf']){
  const doc=await inspect('变更复核',{path:'工程资料/'+path})
  assert.ok(doc.rows.some(row=>row.locator&&row.quote.includes('通道净宽')))
}
const file='现场记录-'+process.pid+'.md'
const path=join(root,file)
const status=async()=> (await inspect('现场核查')).site.changes.find(c=>c.path===file)?.status
await writeFile(path,'东区早班记录',{flag:'wx'})
try {
  assert.equal(await status(),'新增')
  await scan()
  assert.equal(await status(),undefined)
  await writeFile(path,'东区晚班，待复测')
  assert.equal(await status(),'已更新')
  const doc=await inspect('现场核查',{path:file})
  assert.equal(doc.rows[0].quote,'东区晚班，待复测')
} finally {
  await unlink(path)
}
assert.equal(await status(),'未找到')
await scan()
console.log('Six workflows, independent work zones, file locators and site changes passed')
