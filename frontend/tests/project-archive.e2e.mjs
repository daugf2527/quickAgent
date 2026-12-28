import assert from 'node:assert/strict'
import { chromium } from '@playwright/test'

// Run against an isolated service containing the seven engineering fixtures.
const origin = new URL(process.env.ARCHIVE_TEST_URL)
assert.equal(origin.hostname, '127.0.0.1')
const browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH })
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 960 } })
  const errors = []
  page.on('pageerror', e => errors.push(e.message))
  const button = name => page.getByRole('button', { name, exact: true })
  const panel = page.getByRole('region', { name: '工程资料建档' })
  await page.goto(origin.href)
  await button('工程资料建档').click()
  await button('全部资料 7').waitFor()
  const response = page.waitForResponse(r => r.url().endsWith('/project-archive') && r.request().method() === 'POST', { timeout: 45000 })
  await button('扫描项目').click()
  const result = await response
  assert.equal(result.status(), 200)
  const { archive } = await result.json()
  assert.equal(archive.files.length, 7)
  assert.equal(archive.links.find(g => g.part === '东区').members.length, 7)
  assert.equal(archive.links.find(g => g.part === '西区').members.length, 1)
  await button('图纸版次 3').click()
  assert.equal(await panel.getByText('图纸 T-07 B 版').count(), 2)
  await button('待核 2').click()
  await panel.getByText(/同图号同版内容不同/).waitFor()
  await button('参数关联 2').click()
  await panel.getByRole('searchbox').fill('东区')
  await panel.getByText(/施工方案.md · 第 3 行/).click()
  const preview = page.getByRole('tabpanel', { name: '施工方案.md' })
  await preview.getByText(/东区.*通道净宽采用4\.0m/).first().waitFor()
  await page.reload()
  await button('工程资料建档').click()
  await button('全部资料 7').waitFor()
  await panel.getByText(/施工方案.pdf · 第 1 页/).waitFor()
  if (process.env.ARCHIVE_SCREENSHOT) {
    await page.getByRole('complementary', { name: '会话文件抽屉' }).screenshot({
      type: 'jpeg', quality: 72, path: process.env.ARCHIVE_SCREENSHOT,
    })
  }
  assert.deepEqual(errors, [])
  console.log('PASS', result.status(), archive.files.length, archive.issues)
} finally {
  await browser.close()
}
