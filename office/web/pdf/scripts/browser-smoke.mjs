import assert from 'node:assert/strict';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { chromium } from 'playwright';

const url = new URL(process.env.PDF_STUDIO_URL || 'http://127.0.0.1:4282/');
const api = process.env.PDF_API_URL || 'http://127.0.0.1:8082';
const out = process.env.PDF_BROWSER_ARTIFACTS || 'artifacts/browser';
await mkdir(out, { recursive: true });
const browser = await chromium.launch({ channel: process.env.PDF_BROWSER_CHANNEL || 'chrome', headless: true });
const errors = [], outside = [], failures = [], local = new Set();
const screenshot = (page, name) => page.screenshot({ path: join(out, name + '.png'), animations: 'disabled' });
try {
  const context = await browser.newContext({ viewport: { width: 1344, height: 900 }, deviceScaleFactor: 1, acceptDownloads: true });
  const page = await context.newPage();
  await context.route('**/*', route => {
    const request = new URL(route.request().url());
    if (request.origin === url.origin || !['http:', 'https:'].includes(request.protocol)) return route.continue();
    outside.push(request.href); return route.abort();
  });
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
  page.on('pageerror', error => errors.push(error.message));
  page.on('response', response => { if (!response.ok() && response.status() >= 400) failures.push(response.status() + ' ' + response.url()); });
  page.on('request', request => local.add(request.url()));
  const b = selector => page.locator(selector);
  const ready = (angle = 0) => page.waitForSelector('#paper[data-ready="true"][data-rotation="' + angle + '"]');
  const canvas = async selector => page.locator(selector).evaluate(el => el.toDataURL());
  const verifyPixelRegions = async (selector, regions) => page.locator(selector).evaluate((el, crops) => {
    const ctx = el.getContext('2d');
    return crops.map(([x, y, w, h, type]) => {
      const bytes = ctx.getImageData(Math.round(x * el.width), Math.round(y * el.height), Math.round(w * el.width), Math.round(h * el.height)).data;
      let n = 0;
      for (let i = 0; i < bytes.length; i += 4) {
        const [r, g, b, a] = bytes.subarray(i, i + 4);
        if (a > 45 && (type === 'yellow' ? r > 190 && g > 150 && r > b + 48 && g > b + 30 : r < 80 && g > r + 28 && b > r + 16 && g < 140)) n++;
      }
      return n;
    });
  }, regions);
  const download = async (selector, name) => {
    const reply = page.waitForEvent('download'); await b(selector).click(); const file = await reply;
    const path = join(out, name); await file.saveAs(path);
    const bytes = await readFile(path); assert.equal(bytes.subarray(0, 5).toString(), '%PDF-'); return { path, bytes };
  };
  const inspect = async bytes => {
    const response = await fetch(api + '/api/pdf/inspect', { method: 'POST', body: bytes });
    assert(response.ok, await response.clone().text()); return response.json();
  };

  await page.goto(url.href, { waitUntil: 'networkidle' });
  assert(await b('link[rel="stylesheet"][href*="assets/"]').count() === 1, 'production CSS is an independent head stylesheet');
  await b('#sample').click(); await ready();
  await page.waitForFunction(() => document.querySelectorAll('.thumb canvas[data-ready="true"]').length === 3);
  assert.equal(await b('#page-number').innerText(), '1 / 3');
  assert((await b('#page-text').textContent()).includes('The Paper Trail'));
  const originalCanvas = await canvas('#page-canvas');
  await b('#tab-outline').click(); await b('.outline-list button').filter({ hasText: 'A Better Review' }).click();
  await page.waitForFunction(() => document.querySelector('#page-number')?.textContent === '2 / 3'); await ready();
  assert.equal(await b('#page-number').innerText(), '2 / 3');
  await b('#tab-pages').click(); await b('#search').click(); await b('#query').fill('keyword');
  await page.waitForFunction(() => document.querySelector('#search-results')?.textContent === '1 / 3' && !!document.querySelector('.match.current'));
  assert.equal(await b('#page-number').innerText(), '1 / 3');
  await b('#match-next').click();
  await page.waitForFunction(() => document.querySelector('#page-number')?.textContent === '2 / 3' && !!document.querySelector('.match.current'));
  await b('#match-prev').click(); await ready(); await b('#search-close').click();
  const scale = await b('#zoom-value').innerText(); await b('#zoom-in').click(); await ready();
  assert.notEqual(await b('#zoom-value').innerText(), scale); await b('#zoom-fit').click(); await ready();

  const frame = await b('#paper').boundingBox();
  const point = (x, y) => [frame.x + frame.width * x, frame.y + frame.height * y];
  await b('#tool-highlight').click(); await page.mouse.move(...point(.09, .45)); await page.mouse.down(); await page.mouse.move(...point(.62, .478), { steps: 12 }); await page.mouse.up();
  await b('#tool-text').click(); await page.mouse.click(...point(.10, .62));
  const chinese = '中文批注：请复核原始数据';
  await b('#mark-text').fill(chinese); await b('#text-dialog button[type="submit"]').click();
  await b('#tab-marks').click(); await b('.mark-list').getByText(chinese, { exact: true }).waitFor();
  const fonts = await page.evaluate(async text => {
    const loaded = await document.fonts.load('16px "Noto Sans SC"', text);
    return loaded.filter(face => face.status === 'loaded' && face.family.includes('Noto Sans SC')).length;
  }, chinese);
  assert(fonts >= 1, 'CJK font face not loaded');
  const crops = [[.09,.45,.53,.028,'yellow'],[.10,.62,.47,.065,'green']];
  const draftPixels = await verifyPixelRegions('#annotation-layer', crops);
  if (draftPixels[0] <= 100 || draftPixels[1] <= 90) {
    await screenshot(page, 'debug-overlay');
    const allPixels = await verifyPixelRegions('#annotation-layer', [[0, 0, 1, 1, 'yellow']]);
    assert.fail('missing editable overlay pixels: ' + draftPixels + '; entire layer: ' + allPixels + '; marks: ' + await b('.mark-list').innerText());
  }
  await b('#tool-select').click(); await b('#tab-pages').click();
  await b('#search').click(); await b('#query').fill('keyword');
  await page.waitForFunction(() => !!document.querySelector('.match.current'));
  await screenshot(page, 'light'); await b('#search-close').click();
  await b('.thumb-select').nth(1).click(); await ready();
  await b('#rotate').click(); await ready(90);
  await b('#undo').click(); await ready(0);
  await page.keyboard.press('Control+Shift+Z'); await ready(90);
  await b('#theme').click(); assert.equal(await b('html').getAttribute('data-theme'), 'dark');
  await screenshot(page, 'dark');

  const exported = await download('#export', 'paper-trail-edited.pdf');
  const info = await inspect(exported.bytes);
  assert.equal(info.page_count, 3); assert.equal(info.pages[1].rotation, 90);
  assert(exported.bytes.includes(Buffer.from('/SMask')), 'expected alpha mask in exported PDF');
  await b('#file').setInputFiles(exported.path); await ready();
  await page.waitForFunction(() => document.querySelector('#filename')?.textContent === 'paper-trail-edited.pdf' && document.querySelector('#paper')?.dataset.ready === 'true');
  assert.notEqual(await canvas('#page-canvas'), originalCanvas);
  const pixels = await verifyPixelRegions('#page-canvas', crops);
  assert(pixels[0] > 100 && pixels[1] > 90, 'missing solidified PDF pixels: ' + pixels);
  const textBlocks = Array.from({length: 7}, (_, i) => [.112 + .04 * i, .622, .04, .041, 'green']);
  const characters = await verifyPixelRegions('#page-canvas', textBlocks);
  assert(characters.filter(n => n > 6).length >= 5, 'solidified text did not cover the expected glyph region: ' + characters);
  assert((await b('#page-text').textContent()).includes('The Paper Trail'));
  await b('#tab-marks').click(); assert.equal(await b('#sidebar-count').innerText(), '0 条');
  await screenshot(page, 'reimported');
  await b('#next').click(); await ready(90);
  const rotated = await b('#paper').boundingBox(); assert(rotated.width > rotated.height);
  await b('#split').click(); await b('#ranges').fill('2');
  const split = await download('#split-dialog button[type="submit"]', 'paper-trail-page-2.pdf');
  assert.equal((await inspect(split.bytes)).pages[0].rotation, 90);
  await b('#merge-file').setInputFiles(split.path);
  await page.waitForFunction(() => document.querySelector('#footer-pages')?.textContent === '4 页');
  await b('#undo').click(); assert.equal(await b('#footer-pages').innerText(), '3 页');
  await b('#redo').click(); assert.equal(await b('#footer-pages').innerText(), '4 页');
  await page.setViewportSize({ width: 400, height: 740 }); await ready();
  await b('#sidebar').waitFor({ state: 'hidden' });
  assert((await b('#paper').boundingBox()).width > 300, 'mobile sidebar constrained the paper');
  const layout = await page.evaluate(() => ({ width: document.documentElement.scrollWidth, outer: innerWidth }));
  assert.equal(layout.width, layout.outer);
  await screenshot(page, 'mobile');
  assert([...local].some(uri => /pdf\.worker\.min.*\.mjs/.test(uri)), 'real local Worker was not requested');
  assert([...local].some(uri => /noto-sans-sc.*\.woff2?/.test(uri)), 'local CJK fonts were not requested');
  assert.deepEqual(outside, []); assert.deepEqual(failures, []); assert.deepEqual(errors, []);
  const result = { pages: 3, searchHits: 3, consoleErrors: errors.length, failedRequests: failures.length, externalHttpRequests: outside.length, bundledFontFacesUsed: fonts, draftPixels, solidifiedPixels: pixels, importedRotation: info.pages[1].rotation, splitRotation: 90, mergePages: 4 };
  await writeFile(join(out, 'results.json'), JSON.stringify(result, null, 2) + '\n');
  console.log(JSON.stringify(result));
} finally {
  if (errors.length || outside.length || failures.length) console.error({ errors, outside, failures });
  await browser.close();
}

