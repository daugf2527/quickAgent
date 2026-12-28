import test from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { Sha256, sha256BlobStream, sha256Bytes } from '../src/sha256.ts'
import { formatBytesCompact, shouldIncludeEngineeringFile } from '../src/localFolderSync.ts'

test('pure TS SHA-256 matches Node crypto across empty, small, and multi-4MiB chunk boundaries', async () => {
  const cases = [
    new Uint8Array(0),
    Buffer.from('hello world', 'utf8'),
    Buffer.from('水电十四局工程施工方案-尾闸洞-S43-5-5(B)'.repeat(500), 'utf8'),
  ]
  for (const buf of cases) {
    const expected = createHash('sha256').update(buf).digest('hex')
    assert.equal(sha256Bytes(new Uint8Array(buf)), expected)
  }

  // Exact multi-slice boundary (> 4 MiB + tail)
  const bigSize = 4 * 1024 * 1024 + 137_913
  const big = new Uint8Array(bigSize)
  for (let i = 0; i < big.length; i += 17) big[i] = (i * 31 + 7) & 0xff
  const expectedBig = createHash('sha256').update(big).digest('hex')
  const blob = new Blob([big])
  const gotBlob = await sha256BlobStream(blob)
  assert.equal(gotBlob, expectedBig)

  // Incremental multi-update
  const inc = new Sha256()
  inc.update(big.subarray(0, 1000))
  inc.update(big.subarray(1000, 4 * 1024 * 1024))
  inc.update(big.subarray(4 * 1024 * 1024))
  assert.equal(inc.digestHex(), expectedBig)
})

test('shouldIncludeEngineeringFile filters locks/temp/hidden/oversized and keeps valid engineering files', () => {
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/尾闸洞开挖支护图(1).dwg', 28_000_000), true)
  assert.equal(shouldIncludeEngineeringFile('06_EPC合同/合同(OCR).pdf', 150 * 1024 * 1024), true)
  assert.equal(shouldIncludeEngineeringFile('06_EPC合同/超大约900MB.pdf', 900 * 1024 * 1024), true)
  assert.equal(shouldIncludeEngineeringFile('06_EPC合同/超1GB.pdf', 1024 * 1024 * 1024 + 1), false)
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/~$临时锁.docx', 2048), false)
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/a.dwl2', 120), false)
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/a.bak', 10240), false)
  assert.equal(shouldIncludeEngineeringFile('.git/config', 200), false)
  assert.equal(shouldIncludeEngineeringFile('__MACOSX/a.pdf', 2000), false)
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/Thumbs.db', 4096), false)
  assert.equal(shouldIncludeEngineeringFile('01_设计蓝图/空文件.pdf', 0), false)
  assert.equal(formatBytesCompact(427 * 1024 * 1024), '427.0 MB')
})
