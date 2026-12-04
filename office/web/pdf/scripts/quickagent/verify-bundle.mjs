import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { access, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { constants } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

const root = resolve(process.argv[2] || '');
const read = (relative) => readFile(join(root, relative), 'utf8');
const manifest = JSON.parse(await read('plugin.json'));
const names = ['inspect','read_pages','search','merge','split','modify_pages','add_annotations','render_pages'].map(n => 'pdf__' + n);
assert.equal(manifest.version, 1);
assert.equal(manifest.id, 'pdf'); assert.equal(manifest.library, 'pdf'); assert.equal(manifest.enabled_by_default, true);
assert.deepEqual(manifest.tools, names);
assert.deepEqual(manifest.command_tools.map(tool => tool.name), names);
assert.equal(manifest.local_service.program, 'bin/pdf-server');
for (const tool of manifest.command_tools) {
  assert.equal(tool.program, manifest.local_service.program); assert.deepEqual(tool.args, ['--tool']);
  assert.equal(tool.input_schema.type, 'object'); assert.equal(tool.input_schema.additionalProperties, false);
}
await access(join(root, manifest.skill));
const executable = join(root, manifest.local_service.program);
await access(executable, constants.X_OK);
const page = manifest.pages[0]; assert.equal(page.renderer, 'html'); assert.equal(page.entry, 'page/index.html');
const html = await read(page.entry);
assert(/<head>[\s\S]*<link rel="stylesheet"[^>]+href="\.\/assets\/[^\"]+\.css"[\s\S]*<\/head>/.test(html));
for (const [, relative] of html.matchAll(/(?:src|href)="(\.\/[^"#]+)"/g)) await access(join(root, dirname(page.entry), relative));
const assets = await readdir(join(root, 'page/assets'));
const worker = assets.find(name => /^pdf\.worker[^ ]*\.mjs$/.test(name));
assert(worker, 'Missing local PDF.js Worker');
assert(assets.some(name => /noto-sans-sc.+\.woff2$/.test(name)), 'Missing local annotation fonts');
for (const relative of ['page/pdfjs/cmaps','page/pdfjs/wasm','page/pdfjs/standard_fonts','page/licenses']) assert((await readdir(join(root, relative))).length);
const cdn = /(?:https?:)?\/\/(?:cdn\.|cdn[0-9]+\.|[^/\s"']*jsdelivr\.net|unpkg\.com|fonts\.(?:googleapis|gstatic)\.com)/i;
for (const item of ['page/index.html', ...assets.filter(n => /\.(?:m?js|css)$/.test(n)).map(n => 'page/assets/' + n)]) {
  const content = await read(item);
  assert(!cdn.test(content), 'External CDN URL in ' + item);
  if (item.endsWith('.css')) for (const [, , font] of content.matchAll(/url\((["']?)(\.\/[^)"']+)\1\)/g)) await access(join(root, dirname(item), font));
}

const dir = await mkdtemp(join(tmpdir(), 'pdf-bundle-'));
const service = spawn(executable, [], { env: { ...process.env, BIND: '127.0.0.1:0', PORT: 'ignored' }, stdio: ['ignore', 'ignore', 'pipe'] });
const lines = createInterface({ input: service.stderr });
try {
  const origin = await new Promise((resolveOrigin, reject) => {
    const timer = setTimeout(() => reject(new Error('Bundled service did not bind')), 8000);
    service.once('error', error => { clearTimeout(timer); reject(error); });
    service.once('exit', code => { clearTimeout(timer); reject(new Error('Bundled service exited: ' + code)); });
    lines.on('line', line => {
      const match = /http:\/\/127\.0\.0\.1:\d+/.exec(line);
      if (match) { clearTimeout(timer); resolveOrigin(match[0]); }
    });
  });
  const health = await (await fetch(origin + '/api/health')).json();
  assert.deepEqual(health, { ok: true, version: 1 });
  const sample = await fetch(origin + '/api/pdf/sample'); assert(sample.ok);
  await writeFile(join(dir, 'sample.pdf'), Buffer.from(await sample.arrayBuffer()));
  for (const [index, args] of [
    { path:'sample.pdf' },
    { path:'sample.pdf', start_page:1, end_page:2 },
    { path:'sample.pdf', query:'keyword' },
    { paths:['sample.pdf','sample.pdf'], output_path:'merge.pdf' },
    { path:'sample.pdf', ranges:'1,3', output_path:'split.pdf' },
    { path:'sample.pdf', page_ops:[{page:2,rotation:90}], output_path:'modify.pdf' },
    { path:'sample.pdf', annotations:[{page:1,kind:'box',rect:[60,400,100,20]}], output_path:'annotated.pdf' },
    { path:'sample.pdf', pages:[1], output_dir:'images' },
  ].entries()) {
    const tool = manifest.command_tools[index];
    const request = { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: tool.name, arguments: args, workspace_root: dir } };
    const result = spawnSync(executable, tool.args, { cwd: dir, input: JSON.stringify(request) + '\n', encoding: 'utf8', timeout: 35000 });
    assert.equal(result.status, 0, result.stderr || String(result.error));
    assert(Buffer.byteLength(result.stdout) <= 200 * 1024);
    const response = JSON.parse(result.stdout); assert.equal(response.jsonrpc, '2.0'); assert.equal(response.id, 1);
    assert(response.result && !response.error, tool.name + ': ' + JSON.stringify(response));
  }
  const png = await readFile(join(dir, 'images/page-1.png'));
  assert.deepEqual(png.subarray(0, 8), Buffer.from([137,80,78,71,13,10,26,10]));
  async function measure(path) {
    let files = 0, bytes = 0;
    for (const entry of await readdir(path, { withFileTypes: true })) {
      const child = join(path, entry.name);
      if (entry.isDirectory()) { const sub = await measure(child); files += sub.files; bytes += sub.bytes; }
      else { assert(entry.isFile(), 'Unexpected asset type: ' + child); files++; bytes += (await stat(child)).size; }
    }
    return { files, bytes };
  }
  console.log(JSON.stringify({ ...await measure(root), commandTools: names.length, executableBytes: (await stat(executable)).size, localAssets: assets.length, releaseHttp: health.ok, releasePng: true }));
} finally {
  lines.close(); service.kill(); await rm(dir, { recursive: true, force: true });
}

