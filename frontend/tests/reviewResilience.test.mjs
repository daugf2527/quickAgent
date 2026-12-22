import assert from 'node:assert/strict'
import test from 'node:test'
import { classifyToolFailures, reviewImpact, pendingRetrieval } from '../src/model.ts'

test('only scoped transient text lookups qualify for a later recheck', () => {
  const args = { message: 'Q', selected_libraries: ['A'], doc_ids: ['D'], as_of_date: '2026-01-01' }
  const retry = (extra, reason = 'rag-go retriever HTTP 503') =>
    pendingRetrieval('检索知识库', JSON.stringify({ ...args, ...extra }), reason)
  assert.equal(retry({}), JSON.stringify(args))
  assert.equal(retry({ base_url: 'http://example.invalid' }), undefined)
  assert.equal(retry({ image_path: 'plan.pdf' }), undefined)
  assert.equal(retry({ action: 'record' }), undefined)
  assert.equal(retry({}, 'rag-go retriever 403 connection denied'), undefined)
  assert.equal(retry({ selected_libraries: [], doc_ids: [] }), undefined)
})

const lookup = (query, isError) => ({
  kind: 'tool', name: '检索知识库', arguments: JSON.stringify({ message: query }),
  result: { isError, text: isError ? 'HTTP 503 http://127.0.0.1:9100' : 'ok' },
})

test('an unrelated successful lookup cannot close another review item', () => {
  const summary = classifyToolFailures([lookup('A', true), lookup('B', false)])
  assert.equal(summary.hardFailed.length, 1)
  assert.match(reviewImpact(summary.hardFailed[0]), /依据尚未核实/)
  assert.doesNotMatch(reviewImpact(summary.hardFailed[0]), /HTTP|127\.0|503/)
  assert.match(summary.hardFailed[0].reason, /503/)
})
test('the same query can recover without masking human approval', () => {
  const result = classifyToolFailures([lookup('A', true), lookup('A', false),
    { ...lookup('B', true), result: { isError: true, text: '待人工确认' } }])
  assert.deepEqual(result.recovered, ['检索知识库'])
  assert.equal(result.hardFailed.length, 0)
  assert.equal(result.gateBlocked.length, 1)
})
test('a scoped retry closes only matching missing-argument errors', () => {
  const query = 'DL/T 5181-2017 锚喷支护 5.1.4'
  const failure = {...lookup('',true),arguments:JSON.stringify({query}),result:{isError:true,text:'requires explicit selected_libraries, fallback forbidden'}}
  const success = {...lookup('',false),arguments:JSON.stringify({message:query.replace('锚喷支护','锚喷支护施工规范')+' 锚杆', selected_libraries:['规范库']})}
  assert.equal(classifyToolFailures([failure,success]).hardFailed.length,0)
  assert.equal(classifyToolFailures([failure,{...success,arguments:success.arguments.replace('5.1.4','5.1.5')}]).hardFailed.length,1)
  assert.doesNotMatch(reviewImpact({name:failure.name,reason:failure.result.text}),/权限|恢复/)
})
test('CAD recovery requires the original upload name', () => {
  const failure = {...lookup('',true),name:'read_attachment',attachmentName:'原图.dwg',result:{isError:true,text:'UNSUPPORTED_FORMAT'}}
  const success = {...lookup('',false),name:'解析CAD图纸',arguments:JSON.stringify({path:'/dir/uploads/原图.dwg'})}
  assert.equal(classifyToolFailures([failure,success]).hardFailed.length,0)
  assert.equal(classifyToolFailures([failure,{...success,arguments:success.arguments.replace('原图','新图')}]).hardFailed.length,1)
})
