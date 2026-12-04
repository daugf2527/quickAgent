import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { mkdtemp, mkdir, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const url = process.env.MD_URL || 'http://127.0.0.1:4174/'
const remote = new URL(url).origin
const host = process.env.MD_HOST === '1'
const delayed = process.env.MD_DELAY_CSS !== '0' && !host
const artifacts = process.env.MD_SCREENSHOTS
if (artifacts) await mkdir(artifacts, { recursive: true })
const tmp = await mkdtemp(join(tmpdir(), 'markdown-browser-'))
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH || undefined, args: ['--no-sandbox'] })
try {
  const context = await browser.newContext({ acceptDownloads: true, viewport: { width: 1440, height: 960 }, permissions: ['clipboard-read', 'clipboard-write'] })
  const page = await context.newPage()
  const errors = [], external = []
  page.on('pageerror', error => errors.push(error.message))
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()) })
  page.on('request', request => {
    if (request.url().startsWith('http') && new URL(request.url()).origin !== remote) {
      let frame
      try { frame = request.frame() } catch { /* request has no frame yet */ }
      external.push({ url: request.url(), frame })
    }
  })
  page.on('dialog', dialog => dialog.accept())
  if (delayed) await page.route('**/assets/*.css', async route => {
    await new Promise(resolve => setTimeout(resolve, 450)); await route.continue()
  })
  await page.goto(url)
  let studio = page
  if (host) {
    await page.getByRole('button', { name: '办公创作台' }).click()
    await page.getByRole('button', { name: /Markdown 编辑器/ }).click()
    const iframe = await page.locator('iframe[title="Markdown 编辑器"]').elementHandle()
    studio = await iframe.contentFrame()
    assert.ok(studio, 'Markdown editor must be mounted in the QuickAgent iframe')
  }
  const button = id => studio.locator('[data-command="' + id + '"]')
  const source = studio.locator('textarea[aria-label="Markdown 源码"]')
  const article = studio.locator('.md-prose')
  const outline = studio.locator('.outline-list')
  const item = label => outline.getByRole('button', { name: label, exact: true })
  const diagram = article.locator('.diagram-image svg')
  const task = article.getByRole('checkbox', { name: /整理灯塔站照片/ })
  await source.waitFor()
  if (delayed) {
    await page.waitForFunction(() => performance.getEntriesByName('first-contentful-paint').length)
    const first = await page.evaluate(() => {
      const css = document.querySelector('link[rel=stylesheet]')
      return { href: css?.getAttribute('href'), cssEnd: performance.getEntriesByName(css.href)[0]?.responseEnd,
        fcp: performance.getEntriesByName('first-contentful-paint')[0]?.startTime,
        styled: getComputedStyle(document.querySelector('#app')).display === 'grid' }
    })
    assert.match(first.href, /^\.\/assets\/[^/]+\.css$/)
    assert.ok(first.styled && first.cssEnd >= 450 && first.fcp >= first.cssEnd, JSON.stringify(first))
    console.log('No FOUC: stylesheet ' + Math.round(first.cssEnd) + ' ms; FCP ' + Math.round(first.fcp) + ' ms')
  }

  await button('new').click()
  assert.equal(await source.inputValue(), '')
  await button('sample').click()
  const original = await source.inputValue()
  await article.getByRole('heading', { name: '北岬观测手记' }).waitFor()
  assert.equal(await article.locator('table tbody tr').count(), 3)
  assert.equal(await article.locator('.katex math').count(), 2)
  assert.equal(await article.locator('.katex-display .katex-html').count(), 1)
  assert.ok(await article.locator('.hljs-keyword').count())
  await diagram.waitFor()
  assert.match(await diagram.textContent(), /实地采样/)
  assert.ok(await diagram.locator('.flowchart-link').count())
  assert.equal(await outline.getByText('将米转换为厘米').count(), 0)
  assert.equal(await outline.getByRole('button').count(), 6)
  if (artifacts) await page.screenshot({ path: join(artifacts, 'light-split.png') })
  await button('outline').click(); assert.equal(await outline.isVisible(), false)
  await button('outline').click(); assert.equal(await outline.isVisible(), true)

  await source.evaluate(el => { el.scrollTop = (el.scrollHeight - el.clientHeight) * 0.55 })
  async function ratio() {
    return studio.evaluate(() => ['textarea', '.preview-scroll'].map(s => {
      const el = document.querySelector(s); return el.scrollTop / (el.scrollHeight - el.clientHeight)
    }))
  }
  for (let i = 0; i < 20 && Math.abs((await ratio())[1] - 0.55) > 0.04; i++) await new Promise(r => setTimeout(r, 25))
  assert.ok(Math.abs((await ratio())[1] - 0.55) <= 0.04, 'source → preview scroll sync')
  await studio.locator('.preview-scroll').evaluate(el => { el.scrollTop = (el.scrollHeight - el.clientHeight) * 0.24 })
  for (let i = 0; i < 20 && Math.abs((await ratio())[0] - 0.24) > 0.04; i++) await new Promise(r => setTimeout(r, 25))
  assert.ok(Math.abs((await ratio())[0] - 0.24) <= 0.04, 'preview → source scroll sync')
  await item('归档流程').click()
  assert.equal(await source.evaluate(el => el.selectionStart), original.indexOf('## 归档流程'))
  await studio.waitForFunction(() => {
    const title = Array.from(document.querySelectorAll('.md-prose h2')).find(x => x.textContent === '归档流程')
    const panel = document.querySelector('.preview-scroll')
    return title && title.getBoundingClientRect().top >= panel.getBoundingClientRect().top && title.getBoundingClientRect().bottom <= panel.getBoundingClientRect().bottom
  })
  await button('edit').click()
  assert.equal(await source.isVisible(), true); assert.equal(await article.isVisible(), false)
  await button('preview').click()
  assert.equal(await source.isVisible(), false); assert.equal(await article.isVisible(), true)
  await button('theme').click(); await studio.locator('html[data-theme="dark"]').waitFor()
  await diagram.waitFor()
  const graphColors = await diagram.evaluate(svg => {
    const get = (selector, property) => getComputedStyle(svg.querySelector(selector))[property]
    return [get('.node rect', 'fill'), get('.node .label text', 'fill'), get('.flowchart-link', 'stroke')]
  })
  const luminance = value => {
    const channels = value.match(/\d+(?:\.\d+)?/g)?.slice(0, 3).map(channel => Number(channel) / 255)
    assert.equal(channels?.length, 3, value)
    return channels.reduce((sum, c, i) => sum + [0.2126, 0.7152, 0.0722][i] * (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4), 0)
  }
  assert.ok((luminance(graphColors[1]) + 0.05) / (luminance(graphColors[0]) + 0.05) >= 4.5, JSON.stringify(graphColors))
  assert.ok((luminance(graphColors[2]) + 0.05) / (luminance(graphColors[0]) + 0.05) >= 3, JSON.stringify(graphColors))
  if (artifacts) await page.screenshot({ path: join(artifacts, 'dark-preview.png') })

  await task.check()
  assert.match(await source.inputValue(), /- \[x\] 整理灯塔站照片/)
  await page.keyboard.press('Control+z')
  assert.equal(await task.isChecked(), false); assert.equal(await source.inputValue(), original)
  await page.keyboard.press('Control+Shift+z')
  assert.equal(await task.isChecked(), true); assert.match(await source.inputValue(), /- \[x\] 整理灯塔站照片/)
  await button('split').click()
  assert.equal(await source.isVisible(), true); assert.equal(await article.isVisible(), true)
  const word = '野外记录'
  await source.evaluate((el, value) => { const start = el.value.indexOf(value); el.setSelectionRange(start, start + value.length) }, word)
  await button('bold').click()
  assert.match(await source.inputValue(), /\*\*野外记录\*\*/)
  await button('undo').click()
  assert.equal(await source.evaluate(el => el.value.slice(el.selectionStart, el.selectionEnd)), word)
  await button('redo').click()
  assert.match(await source.inputValue(), /\*\*野外记录\*\*/)
  if (!host) {
    await article.getByRole('button', { name: '复制代码' }).click()
    assert.match(await studio.evaluate(() => navigator.clipboard.readText()), /def to_centimetres/)
  }

  await source.focus(); await page.keyboard.press('Control+h')
  await studio.getByRole('searchbox', { name: '查找内容' }).fill('海鸟湾')
  assert.match(await studio.locator('[data-matches]').textContent(), /1 \/ 3/)
  await studio.getByRole('textbox', { name: '替换为' }).fill('南湾')
  await button('replace-all').click()
  assert.doesNotMatch(await source.inputValue(), /海鸟湾/)
  assert.match(await source.inputValue(), /南湾/)
  await button('close-search').click()
  const endText = await source.inputValue()
  let downloaded = page.waitForEvent('download')
  await page.keyboard.press('Control+s')
  const md = await downloaded
  const mdPath = join(tmp, md.suggestedFilename())
  await md.saveAs(mdPath)
  assert.equal(await readFile(mdPath, 'utf8'), endText)
  await button('new').click()
  await studio.locator('[data-open]').setInputFiles(mdPath)
  await studio.getByText('已打开 ' + md.suggestedFilename(), { exact: true }).waitFor()
  assert.equal(await source.inputValue(), endText)

  downloaded = page.waitForEvent('download')
  await studio.locator('.export-menu summary').click()
  await button('export-html').click()
  const html = await downloaded
  const htmlPath = join(tmp, html.suggestedFilename())
  await html.saveAs(htmlPath)
  const markup = await readFile(htmlPath, 'utf8')
  assert.match(markup, /data:font\/woff2;base64,/)
  assert.match(markup, /<svg[^>]+id="md-diagram-/)
  assert.doesNotMatch(markup, /<script|<link/)
  const offline = await browser.newContext({ offline: true })
  const standalone = await offline.newPage()
  standalone.on('pageerror', error => errors.push(error.message))
  standalone.on('console', message => { if (message.type() === 'error') errors.push(message.text()) })
  await standalone.goto(pathToFileURL(htmlPath).href)
  await standalone.locator('.diagram-image svg').waitFor()
  assert.ok(await standalone.evaluate(async () => {
    await document.fonts.ready
    return !!document.querySelector('.katex math') && [...document.fonts].some(font => font.status === 'loaded')
  }))
  await offline.close()

  const sampleForDrop = '# 拖放检验\r\n\r\n[不可访问](javascript:example)\r\n\r\n![不可见](https://example.org/remote.png)\r\n\r\n~~~~~~~~mermaid\r\nnot a valid Mermaid diagram\r\n~~~~~~~~\r\n'
  await studio.locator('#app').evaluate((root, text) => {
    const dataTransfer = new DataTransfer()
    dataTransfer.items.add(new File([text], '验收.markdown', { type: 'text/markdown' }))
    root.dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true }))
  }, sampleForDrop)
  await article.getByRole('heading', { name: '拖放检验' }).waitFor()
  await article.locator('.diagram-error').waitFor()
  assert.equal(await article.getByText('不可访问').getAttribute('href'), null)
  assert.equal(await article.locator('img').count(), 0)
  downloaded = page.waitForEvent('download'); await page.keyboard.press('Control+s')
  const crlf = await downloaded
  await crlf.saveAs(join(tmp, 'crlf.md'))
  assert.equal(await readFile(join(tmp, 'crlf.md'), 'utf8'), sampleForDrop)

  if (!host) {
    await page.setViewportSize({ width: 390, height: 844 })
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth || document.querySelector('#app').scrollWidth > innerWidth)
    assert.equal(overflow, false, 'mobile root must not scroll horizontally')
  }
  const studioExternal = external.filter(request => !host || request.frame === studio).map(request => request.url)
  assert.deepEqual(studioExternal, [], 'no external requests from the Markdown editor')
  assert.deepEqual(errors, [], 'browser console and page errors')
  console.log('Markdown Chromium OK: sample GFM/KaTeX/Mermaid, outline, three modes, both scroll directions, task undo/redo, bold and selection, find/replace, MD drag/CRLF round trips, offline HTML, invalid diagram; 0 errors and 0 external requests')
} finally {
  await browser.close()
  await rm(tmp, { recursive: true, force: true })
}
