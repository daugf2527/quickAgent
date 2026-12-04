import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const base = process.env.WORD_URL || 'http://127.0.0.1:5173/'
const production = process.env.WORD_PRODUCTION === '1'
const inHost = process.env.WORD_HOST === '1'
const tmp = await mkdtemp(join(tmpdir(), 'word-browser-'))
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH || undefined, args: ['--no-sandbox'] })
try {
  const page = await browser.newPage({ acceptDownloads: true, viewport: { width: 1440, height: 960 } })
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()) })
  if (production) await page.route('**/assets/*.css', async route => {
    await new Promise(resolve => setTimeout(resolve, 450)); await route.continue()
  })
  await page.goto(base)
  let editorPage = page
  if (inHost) {
    await page.getByRole('button', { name: '办公创作台' }).click()
    await page.getByRole('button', { name: /Word 编辑器/ }).click()
    const iframe = await page.locator('iframe[title="Word 编辑器"]').elementHandle()
    editorPage = await iframe.contentFrame()
    assert.ok(editorPage, 'Word editor must be mounted in the QuickAgent iframe')
  }
  await editorPage.getByText('服务已连接',{exact:true}).waitFor()
  if (production) {
    const first = await editorPage.evaluate(async () => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      const css = document.querySelector('link[rel=stylesheet]')
      return { href: css?.getAttribute('href'), cssEnd: performance.getEntriesByName(css.href)[0]?.responseEnd,
        fcp: performance.getEntriesByName('first-contentful-paint')[0]?.startTime,
        styled: getComputedStyle(document.querySelector('.wb')).display === 'grid' }
    })
    assert.match(first.href, /^\.\/assets\/.*\.css$/); assert.ok(first.styled)
    assert.ok(first.cssEnd >= 400 && first.fcp >= first.cssEnd-20, JSON.stringify(first))
    console.log('PASS render-blocking CSS (CSS ' + Math.round(first.cssEnd) + 'ms, FCP ' + Math.round(first.fcp) + 'ms)')
  }
  const command = (name) => editorPage.locator('[data-command="' + name + '"]:visible').first()
  const editor = (id) => editorPage.locator('[data-edit="' + id + '"]')
  const body = editor('intro'), cell = editor('p11')
  await command('sample').click(); assert.equal(await editorPage.locator('h1.editable').innerText(),'产品项目计划')
  await editorPage.locator('#outline [data-id="timeline"]').click()
  await editorPage.waitForFunction(() => document.querySelector('.wb-canvas').scrollTop>100 && document.querySelector('#outline [aria-current]').dataset.id==='timeline')
  await body.fill('浏览器验收：协作文档需要复核。')
  await body.press('ControlOrMeta+a')
  await command('bold').click()
  assert.equal(await body.locator('span').first().evaluate(node => getComputedStyle(node).fontWeight), '700')
  await editorPage.locator('#block-type').selectOption('h3')
  assert.equal(await body.evaluate(node=>node.tagName), 'H3')
  await editorPage.locator('#block-type').selectOption('paragraph')
  assert.equal(await body.evaluate(node=>node.tagName), 'P')
  await cell.fill('协作交付与复核')
  await page.keyboard.press('ControlOrMeta+z'); assert.equal(await cell.innerText(),'需求摘要、问题清单')
  await page.keyboard.press('ControlOrMeta+Shift+z'); assert.equal(await cell.innerText(),'协作交付与复核')
  await command('row-add').click(); assert.equal(await editorPage.locator('table tr').count(), 5)
  await page.keyboard.press('ControlOrMeta+z'); assert.equal(await editorPage.locator('table tr').count(), 4)
  await command('col-add').click(); assert.equal(await editorPage.locator('table tr:first-child td').count(), 4)
  await page.keyboard.press('ControlOrMeta+z'); assert.equal(await editorPage.locator('table tr:first-child td').count(), 3)
  await page.keyboard.press('ControlOrMeta+f'); await editorPage.locator('#query').fill('复核'); await editorPage.locator('#replacement').fill('签收')
  assert.equal(await editorPage.locator('#matches').innerText(), '1 / 2')
  await command('replace-all').click()
  assert.match(await body.innerText(), /需要签收/); assert.equal(await cell.innerText(),'协作交付与签收')
  await command('close-search').click()
  const state = () => editorPage.locator('.paper').evaluateAll(pages=>pages.map(p=>Array.from(p.querySelectorAll('[data-edit]')).map(n=>({ id:n.dataset.edit, tag:n.tagName, text:n.textContent, align:n.style.textAlign, spans:Array.from(n.querySelectorAll('span')).map(s=>[s.textContent,s.getAttribute('style')]) }))))
  const expected = await state()
  const downloaded = page.waitForEvent('download')
  await page.keyboard.press('ControlOrMeta+s')
  const file = await downloaded; assert.equal(file.suggestedFilename(),'产品项目计划.docx')
  const filepath = join(tmp, 'roundtrip.docx'); await file.saveAs(filepath)
  assert.deepEqual((await readFile(filepath)).subarray(0,4), Buffer.from([80,75,3,4]))
  await command('new').click()
  await editorPage.locator('#doc-file').setInputFiles(filepath)
  await editorPage.getByText('已载入 roundtrip.docx',{exact:true}).waitFor()
  assert.deepEqual(await state(), expected)
  await page.setViewportSize({width:390,height:844})
  assert.ok(await editorPage.evaluate(()=>document.documentElement.scrollWidth===window.innerWidth))
  assert.deepEqual(errors,[])
  console.log('PASS sample, outline, paragraph, bold, heading, cell and table structure, undo/redo, find/replace, real DOCX download/reimport, and 0 browser errors')
} finally {
  await browser.close(); await rm(tmp,{recursive:true,force:true})
}

