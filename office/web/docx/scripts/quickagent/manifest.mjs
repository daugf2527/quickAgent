import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { constants, accessSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const program = 'bin/word-server'
const string = (description) => ({ type: 'string', ...(description ? { description } : {}) })
const integer = (description) => ({ type: 'integer', minimum: 0, description })
const flag = { type: 'boolean', default: false }
const list = items => ({ type: 'array', items })
const object = (properties, required) => ({ type: 'object', properties, ...(required.length ? { required } : {}), additionalProperties: false })
const blockId = { type: 'string', minLength: 1, maxLength: 128 }
const run = object({ text: string(), bold: flag, italic: flag, underline: flag, strike: flag,
  color: { type: 'string', pattern: '^#[0-9a-fA-F]{6}$' }, fontSizePt: { type: 'number', minimum: 1, maximum: 1638, multipleOf: 0.5 }, fontFamily: string() }, ['text'])
const align = { type: 'string', enum: ['left', 'center', 'right', 'justify'], default: 'left' }
const typed = (type, rest, required) => object({ id: blockId, type: { type: 'string', const: type }, ...rest }, ['id', 'type', ...required])
const paragraph = typed('paragraph', { align, runs: list(run) }, ['runs'])
const cell = object({ id: blockId, blocks: { ...list(paragraph), minItems: 1 } }, ['id', 'blocks'])
const row = object({ id: blockId, cells: { ...list(cell), minItems: 1 } }, ['id', 'cells'])
const blocks = list({ oneOf: [
  paragraph,
  typed('heading', { align, level: { type: 'integer', minimum: 1, maximum: 3 }, runs: list(run) }, ['level', 'runs']),
  typed('list_item', { ordered: { type: 'boolean' }, level: { type: 'integer', minimum: 0, maximum: 8 }, runs: list(run) }, ['ordered', 'level', 'runs']),
  typed('table', { rows: { ...list(row), minItems: 1 } }, ['rows']),
  typed('image', { mediaId: string('引用文档 media 字典中的资源'), widthPx: { type: 'number', exclusiveMinimum: 0 }, heightPx: { type: 'number', exclusiveMinimum: 0 }, alt: string() }, ['mediaId', 'widthPx', 'heightPx', 'alt']),
  typed('page_break', {}, []),
] })
const mm = { type: 'number' }
const page = object({ widthMm: mm, heightMm: mm, marginsMm: object({ top: mm, right: mm, bottom: mm, left: mm }, ['top', 'right', 'bottom', 'left']) }, ['widthMm', 'heightMm', 'marginsMm'])
const document = object({ version: { type: 'integer', const: 1 }, title: string(), page, blocks, media: { type: 'object', additionalProperties: object({ mime: string(), dataBase64: string() }, ['mime', 'dataBase64']) } }, ['version', 'title', 'page', 'blocks', 'media'])
const content = { text: string('与 runs 二选一；采用原先首个文字片段的样式'), runs: list(run) }
const eitherContent = { oneOf: [{ required: ['text'] }, { required: ['runs'] }] }
const pagination = {
  start_index: integer('分页起始索引（从 0 开始）'),
  limit: { type: 'integer', minimum: 1, maximum: 500, default: 50 },
  fragment_offset: integer('仅在上页返回 next_fragment_offset 时，按该字节偏移续读同一项'),
}
const pathSchema = string('工作区内的 .docx 路径，优先使用相对路径')
const tool = (name, description, properties, required = [], constraints = {}) => ({
  name: 'word__' + name, description, program, args: ['--tool'],
  input_schema: { ...object({ path: pathSchema, ...properties }, ['path', ...required]), ...constraints },
})
const command_tools = [
  tool('get_outline', '分页读取 Word 的标题大纲和全篇字数、块数、表格数。', pagination),
  tool('read_blocks', '分页读取 Word 结构化块。超长项返回 fragment.text；按 next_fragment_offset 续读并拼接为 JSON。', { ...pagination, block_ids: list(blockId) }),
  tool('replace_block', '按 ID 替换正文、标题或列表项的文字和样式，保留块的类型。', { block_id: blockId, ...content }, ['block_id'], eitherContent),
  tool('insert_blocks', '在目标块后插入结构化块。未指定 after_block_id 或传入 null 时插在文首。', { after_block_id: { type: ['string', 'null'] }, blocks }, ['blocks']),
  tool('delete_blocks', '按 ID 删除指定块；任意 ID 不存在时不写回。', { block_ids: list(blockId) }, ['block_ids']),
  tool('update_table_cell', '按表格 ID 及零基行列索引，编辑单元格的首个段落。', { table_id: blockId, row: integer('零基行索引'), col: integer('零基列索引'), ...content }, ['table_id', 'row', 'col'], eitherContent),
  tool('search_replace', '字面查找替换（包括表格）。设置 dry_run 只预览命中数量，不写回。', { query: { type: 'string', minLength: 1 }, replacement: string(), case_sensitive: flag, dry_run: flag }, ['query', 'replacement']),
  tool('create_docx', '创建 Word 文件，可传入标题和结构化块，或传入完整 AST。默认不覆盖。', { title: string(), blocks, document, overwrite: flag }),
]
const manifest = {
  version: 1, id: 'word', library: 'word', title: 'Word 编辑器', enabled_by_default: true, skill: 'SKILL.md',
  pages: [
    { id: 'studio', title: 'Word 编辑器', entry: 'page/index.html', renderer: 'html' },
    { id: 'studio-iced', title: 'Word 编辑器（原生）', entry: 'bin/word-iced', renderer: 'iced' },
  ],
  local_service: { program }, tools: command_tools.map(t => t.name), command_tools,
}

const root = process.argv[2]
assert.ok(root, 'usage: node manifest.mjs <bundle-directory>')
assert.match(readFileSync(join(root, manifest.skill), 'utf8'), /^---\r?\nname: word\r?\ndescription: \S[^\r\n]*\r?\n---\r?\n/)
const html = readFileSync(join(root, manifest.pages[0].entry), 'utf8')
const stylesheet = html.match(/<link\b[^>]*\brel="stylesheet"[^>]*\bhref="(\.\/assets\/[\w.-]+\.css)"[^>]*>/)?.[1]
const module = html.match(/<script\b[^>]*\btype="module"[^>]*\bsrc="(\.\/assets\/[\w.-]+\.js)"[^>]*>/)?.[1]
assert.ok(stylesheet && module && html.indexOf('rel="stylesheet"') < html.indexOf('</head>'), 'HTML must load separate relative CSS in <head> and relative JavaScript')
for (const asset of [stylesheet, module, 'word.svg']) accessSync(join(root, 'page', asset), constants.R_OK)
const binary = join(root, process.platform === 'win32' ? program + '.exe' : program)
accessSync(binary, process.platform === 'win32' ? constants.R_OK : constants.X_OK)
const probe = spawnSync(binary, ['--tool'], {
  input: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'word-bundle-check' }) + '\n', timeout: 3000, maxBuffer: 200 * 1024,
})
if (probe.error) throw probe.error
assert.equal(probe.status, 0)
assert.equal(probe.stderr.length, 0)
const response = JSON.parse(probe.stdout.toString('utf8'))
assert.equal(response.jsonrpc, '2.0')
assert.equal(response.id, 1)
assert.equal(response.error?.code, -32601)
// Use the same full-address BIND format as the QuickAgent local_service launcher.
const server = spawn(binary, [], { env: { ...process.env, BIND: '127.0.0.1:0', PORT: '0' }, stdio: ['ignore', 'ignore', 'pipe'] })
try {
  const address = await new Promise((resolve, reject) => {
    let log = ''
    const timer = setTimeout(() => reject(new Error('word-server did not start: ' + log)), 5000)
    server.once('error', error => { clearTimeout(timer); reject(error) })
    server.once('exit', code => { clearTimeout(timer); reject(new Error('word-server exited (' + code + '): ' + log)) })
    server.stderr.setEncoding('utf8').on('data', chunk => {
      log += chunk
      const address = log.match(/^word-server listening on (127\.0\.0\.1:\d+)$/m)?.[1]
      if (address) { clearTimeout(timer); resolve(address) }
    })
  })
  const health = await fetch('http://' + address + '/api/health', { signal: AbortSignal.timeout(5000) })
  assert.equal(health.status, 200)
  assert.equal((await health.json()).ok, true)
} finally {
  server.kill()
}
writeFileSync(join(root, 'plugin.json'), JSON.stringify(manifest, null, 2) + '\n', { mode: 0o644 })
console.log('Validated plugin manifest, SKILL frontmatter, HTML/assets, HTTP health, and JSON-RPC entry point')
