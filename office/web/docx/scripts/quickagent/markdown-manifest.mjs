import assert from 'node:assert/strict'
import { readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const [root] = process.argv.slice(2)
assert.ok(root, 'Expected a bundle staging directory')
const skill = readFileSync(join(root, 'SKILL.md'), 'utf8')
const header = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(skill)?.[1] ?? ''
assert.match(header, /^name:[ \t]*markdown[ \t]*$/m)
assert.match(header, /^description:[ \t]*\S.*$/m)
const entry = 'page/index.html'
const markup = readFileSync(join(root, entry), 'utf8')
const refs = [...markup.matchAll(/\b(?:href|src)\s*=\s*(["'])([^"']+)\1/gi)].map(match => match[2])
assert.ok(refs.includes('./markdown.svg'), 'Missing local icon')
assert.ok(refs.some(ref => /^\.\/assets\/[^/]+\.css$/.test(ref)), 'Expected standalone stylesheet')
assert.ok(refs.some(ref => /^\.\/assets\/[^/]+\.js$/.test(ref)), 'Expected local script')
for (const ref of refs) {
  assert.match(ref, /^\.\/(?:markdown\.svg|assets\/[\w.-]+\.(?:css|js))$/, 'Nonlocal HTML reference: ' + ref)
  assert.ok(statSync(join(root, 'page', ref)).isFile(), 'Missing asset: ' + ref)
}
const manifest = {
  version: 1, id: 'markdown', library: 'markdown', title: 'Markdown 编辑器',
  enabled_by_default: true, skill: 'SKILL.md',
  pages: [
    { id: 'studio', title: 'Markdown 编辑器', entry, renderer: 'html' },
    { id: 'studio-iced', title: 'Markdown 编辑器（原生）', entry: 'bin/markdown-iced', renderer: 'iced' },
  ],
}
writeFileSync(join(root, 'plugin.json'), JSON.stringify(manifest, null, 2) + '\n')
