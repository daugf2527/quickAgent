import assert from 'node:assert/strict';
import { createReadStream } from 'node:fs';
import { mkdir, readFile, stat, writeFile } from 'node:fs/promises';
import { basename, join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { chromium } from 'playwright';

const url = new URL(process.env.PDF_STUDIO_URL || 'http://127.0.0.1:4282/');
const out = process.env.PDF_LARGE_ARTIFACTS || 'artifacts/large-pdf';
const fixture = process.env.PDF_TEST_FIXTURE || join(out, 'scan-72mib.pdf');
const size = (await stat(fixture).catch(() => assert.fail('Generate the fixture with PDF_TEST_FIXTURE set when running large_scan_all_eight_tools_and_input_limit.'))).size;
const MiB = 1024 * 1024;
assert(size > 72 * MiB);
await mkdir(out, { recursive: true });
const browser = await chromium.launch({ channel: process.env.PDF_BROWSER_CHANNEL || 'chrome', headless: true });
const errors = [], failures = [], outside = [], puts = [], operations = [], deletes = [];
let sampling;
try {
  const context = await browser.newContext({ viewport: { width: 1344, height: 900 }, deviceScaleFactor: 1, acceptDownloads: true });
  const page = await context.newPage();
  page.setDefaultTimeout(45_000);
  await context.route('**/*', route => {
    const current = new URL(route.request().url());
    if (['http:', 'https:'].includes(current.protocol) && current.origin !== url.origin) {
      outside.push(current.href); return route.abort();
    }
    return route.continue();
  });
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
  page.on('pageerror', error => errors.push(error.message));
  page.on('requestfailed', req => failures.push(req.url() + ' ' + req.failure()?.errorText));
  page.on('response', response => {
    const path = new URL(response.url()).pathname;
    if (response.status() >= 400) failures.push(response.status() + ' ' + path);
    if (response.request().method() === 'DELETE' && path.includes('/pdf/uploads/')) deletes.push({ path, status: response.status() });
  });
  page.on('request', req => {
    const path = new URL(req.url()).pathname;
    if (req.method() === 'PUT') puts.push({ path, offset: Number(req.headers()['x-chunk-offset']), type: req.headers()['content-type'] });
    if (req.method() === 'POST' && /\/(export|merge|split)$/.test(path)) operations.push({ action: basename(path), payload: req.postDataJSON() });
  });
  const b = selector => page.locator(selector);
  const readMetrics = () => b('#paper').evaluate(el => ({ bytes: +el.dataset.readBytes, requests: +el.dataset.readRequests, size: +el.dataset.pdfBytes }));
  const ready = async (title, rotation = 0) => page.waitForFunction(({ title, rotation }) => {
    const paper = document.querySelector('#paper');
    return paper?.dataset.ready === 'true' && +paper.dataset.rotation === rotation && document.querySelector('#page-text')?.textContent.includes(title) && !!paper.dataset.readBytes;
  }, { title, rotation });
  const screenshot = name => page.screenshot({ path: join(out, name + '.png'), animations: 'disabled' });
  const pixelCount = regions => b('#page-canvas').evaluate((el, crops) => crops.map(([x,y,w,h]) => {
    const bytes = el.getContext('2d').getImageData(Math.round(x * el.width), Math.round(y * el.height), Math.round(w * el.width), Math.round(h * el.height)).data;
    let total = 0;
    for (let i = 0; i < bytes.length; i += 4) {
      const [r, g, b] = bytes.subarray(i, i + 3);
      if (r < 80 && g > r + 28 && b > r + 16 && g < 140) total++;
    }
    return total;
  }), regions);
  const canvas = () => b('#page-canvas').evaluate(el => el.toDataURL());
  const download = async (selector, name) => {
    const pending = page.waitForEvent('download');
    await b(selector).click();
    const path = join(out, name);
    await (await pending).saveAs(path);
    return path;
  };
  const inspect = async path => {
    const response = await fetch(new URL('api/pdf/inspect', url), { method: 'POST', headers: { 'Content-Type': 'application/pdf' }, body: createReadStream(path), duplex: 'half' });
    assert(response.ok, 'inspect: ' + response.status);
    return response.json();
  };

  await page.goto(url.href, { waitUntil: 'networkidle' });
  const system = await browser.newBrowserCDPSession();
  const client = await context.newCDPSession(page);
  let baseline, firstFrame, peak = 0, peakOpen = 0, opening = true;
  let measuring = false;
  async function rss() {
    const { processInfo } = await system.send('SystemInfo.getProcessInfo');
    const renderers = processInfo.filter(p => p.type === 'renderer');
    const samples = await Promise.all(renderers.map(async p => {
      try { return Number((await readFile('/proc/' + p.id + '/status', 'ascii')).match(/^VmRSS:\s+(\d+)/m)?.[1] ?? 0) * 1024; }
      catch (err) { if (err.code === 'ENOENT') return 0; throw err; }
    }));
    return samples.reduce((a, b) => a + b, 0);
  }
  baseline = await rss();
  peak = peakOpen = baseline;
  let memoryError;
  const sampleRss = async () => {
    if (measuring) return;
    measuring = true;
    try {
      const bytes = await rss();
      peak = Math.max(peak, bytes);
      if (opening) peakOpen = Math.max(peakOpen, bytes);
    } catch (err) { memoryError = err; }
    finally { measuring = false; }
  };
  sampling = setInterval(sampleRss, 50);
  const before = performance.now();
  await b('#file').setInputFiles(fixture);
  await ready('The Paper Trail');
  const elapsedMs = Math.round(performance.now() - before);
  const first = await readMetrics();
  firstFrame = await rss();
  peakOpen = Math.max(peakOpen, firstFrame);
  opening = false;
  assert.equal(first.size, size);
  assert(first.bytes > 0 && first.bytes < size / 2, 'first page read too much: ' + JSON.stringify(first));
  assert(first.requests > 0);
  assert.equal(puts.length, 0, 'opening a local file must not upload it');
  assert(baseline > 0 && firstFrame > 0, 'Chrome renderer RSS unavailable');

  const regions = Array.from({ length: 7 }, (_, i) => [.112 + .04 * i, .622, .04, .041]);
  const original = await pixelCount(regions);
  const frame = await b('#paper').boundingBox();
  await b('#tool-text').click();
  await page.mouse.click(frame.x + frame.width * .10, frame.y + frame.height * .62);
  const chinese = '中文批注：请复核原始数据';
  await b('#mark-text').fill(chinese);
  await b('#text-dialog button[type="submit"]').click();
  await b('#tab-marks').click();
  await b('.mark-list').getByText(chinese, { exact: true }).waitFor();
  await screenshot('large-draft-light');
  await b('#tool-select').click();
  await b('#rotate').click(); await ready('The Paper Trail', 90);
  await b('#tab-pages').click();
  await b('#move-down').click();
  assert.equal(await b('#page-number').innerText(), '2 / 3');
  await b('#theme').click();
  await screenshot('large-draft-dark');

  const exported = await download('#export', 'large-export.pdf');
  const exportedSize = (await stat(exported)).size;
  assert(exportedSize > 72 * MiB);
  const uploadOffsets = Array.from({ length: Math.ceil(size / (8 * MiB)) }, (_, i) => i * 8 * MiB);
  assert.deepEqual(puts.map(p => p.offset), uploadOffsets);
  const primaryUpload = puts[0].path;
  assert(puts.every(p => p.path === primaryUpload && p.type === 'application/octet-stream'));
  await b('#split').click();
  await b('#ranges').fill('1-2');
  const split = await download('#split-dialog button[type="submit"]', 'large-split.pdf');
  assert.equal(puts.length, uploadOffsets.length, 'split reuploaded the original');
  const splitSize = (await stat(split)).size;
  assert(splitSize > 36 * MiB);
  const exportedMeta = await inspect(exported), splitMeta = await inspect(split);
  assert.equal(exportedMeta.page_count, 3);
  assert.equal(splitMeta.page_count, 2);
  assert.equal(exportedMeta.pages[1].rotation, 90);
  assert.equal(splitMeta.pages[1].rotation, 90);

  const sample = await fetch(new URL('api/pdf/sample', url));
  assert(sample.ok);
  const extra = join(out, 'merge-extra.pdf');
  await writeFile(extra, Buffer.from(await sample.arrayBuffer()));
  await b('#merge-file').setInputFiles(extra);
  await ready('A Better Review');
  assert.equal(await b('#page-number').innerText(), '1 / 6');
  await b('#next').click(); await ready('The Paper Trail', 90);
  assert.equal(await b('#page-number').innerText(), '2 / 6');
  const mergedPixels = await canvas();
  await screenshot('large-merged');
  assert.equal(puts.length, uploadOffsets.length + 1, 'merge reuploaded the original');
  assert.deepEqual(operations.map(o => o.action), ['export', 'split', 'merge']);
  for (const op of operations) {
    const draft = op.payload.primary ?? op.payload;
    assert.equal(draft.docId, basename(primaryUpload));
    assert.deepEqual(draft.pageOps.map(p => p.page), [2,1,3]);
    assert(draft.annotations.some(a => a.kind === 'png' && a.page === 2));
    assert(!('pdfBase64' in draft));
  }
  await page.waitForFunction(() => !document.querySelector('#undo')?.disabled);
  await b('#undo').click();
  assert.equal(await b('#footer-pages').innerText(), '3 页');
  await b('#redo').click();
  assert.equal(await b('#footer-pages').innerText(), '6 页');
  for (const [path, pages] of [[exported, 3], [split, 2]]) {
    await b('#file').setInputFiles(path);
    await ready('A Better Review');
    assert.equal(await b('#page-number').innerText(), '1 / ' + pages);
    await b('#next').click(); await ready('The Paper Trail', 90);
    assert.equal(await canvas(), mergedPixels, 'split/export/merge changed the rasterized annotation');
  }
  await screenshot('large-reimported');
  const stats = await client.send('Runtime.getHeapUsage');
  await Promise.all([sampleRss(), page.waitForFunction(() => !document.querySelector('#status')?.classList.contains('error'))]);
  clearInterval(sampling);
  if (memoryError) throw memoryError;
  const rotatedRegions = regions.map(([x,y,w,h]) => [1-y-h, x, h, w]);
  const marked = await pixelCount(rotatedRegions);
  assert(marked.filter((n, i) => n > original[i] + 6).length >= 5, 'missing Chinese glyph pixels: ' + marked);
  assert(deletes.some(item => item.path === primaryUpload && item.status === 204));
  assert(deletes.some(item => item.path === puts.at(-1).path && item.status === 204));
  assert.deepEqual(outside, []);
  assert.deepEqual(failures, []);
  assert.deepEqual(errors, []);
  const result = {
    fixtureBytes: size, firstScreenMs: elapsedMs, firstScreenBytes: first.bytes, firstScreenRangeRequests: first.requests,
    rendererMemory: { baselineRssBytes: baseline, firstScreenRssBytes: firstFrame, openingPeakRssBytes: peakOpen, workflowPeakRssBytes: Math.max(peak, firstFrame), jsHeapSnapshot: stats, method: 'Linux /proc Chrome renderer RSS summed; sampled every 50 ms, includes idle/spare renderers; not a whole-browser maximum' },
    exportedBytes: exportedSize, splitBytes: splitSize, mergedPages: 6, allOutputsAnnotationPixelsMatch: true,
    chineseGlyphRegions: marked, importedRotation: 90, pageOrder: [2,1,3], uploadedChunks: puts.length,
    releasedUploadSessions: deletes.length, consoleErrors: errors.length, failedRequests: failures.length, externalHttpRequests: outside.length,
  };
  await writeFile(join(out, 'results.json'), JSON.stringify(result, null, 2) + '\n');
  console.log(JSON.stringify(result));
} finally {
  clearInterval(sampling);
  if (errors.length || outside.length || failures.length) console.error({ errors, outside, failures });
  await browser.close();
}
