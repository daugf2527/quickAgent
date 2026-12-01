import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'

const root = fileURLToPath(new URL('../', import.meta.url))
const configFile = fileURLToPath(new URL('../vite.config.ts', import.meta.url))
const serverOptions = { root, configFile, server: { middlewareMode: true, hmr: false }, optimizeDeps: { noDiscovery: true, entries: [], include: [] }, appType: 'custom' }
const Component = () => null
const owner = (id, origin, scope, renderer = 'react') => ({
  id, name: id, title: id, description: id, enabled: true, scope, origin, inject: [], tools: [],
  pages: [{ id: 'view', title: 'view', renderer, entry: id + '.view' }],
})

test('page contributions obey package ownership, scope, declaration and disposal', async () => {
  const server = await createServer(serverOptions)
  try {
    const { PluginPagesStore } = await server.ssrLoadModule('/src/plugins/pages.ts')
    const pages = new PluginPagesStore()
    const builtin = owner('builtin-test', 'builtin', 1), external = owner('external-test', 'external', 2)
    const published = []
    const off = pages.subscribe(() => published.push(pages.getSnapshot().pages.length))
    pages.setPackages([builtin, external])
    const offBuiltin = pages.register(builtin, 'view', 'builtin-test.view', Component)
    pages.register(external, 'view', 'external-test.view', Component)
    assert.deepEqual(pages.getSnapshot().pages.map(page => [page.owner, page.scope, page.id]), [['builtin-test', 1, 'view'], ['external-test', 2, 'view']])
    assert.equal(published.at(-1), 2)
    // The disposer is idempotent: a second call must not publish again.
    const publishedBefore = published.length
    offBuiltin()
    offBuiltin()
    assert.equal(published.length, publishedBefore + 1)
    assert.deepEqual(pages.getSnapshot().pages.map(page => page.owner), ['external-test'])
    // Only an installed, enabled package in the scope it claims may contribute a declared page.
    assert.throws(() => pages.register({ ...external, scope: 99 }, 'view', 'external-test.view', Component), /作用域/)
    assert.throws(() => pages.register({ ...external, scope: null }, 'view', 'external-test.view', Component), /作用域/)
    assert.throws(() => pages.register(external, 'other', 'external-test.view', Component), /作用域/)
    assert.throws(() => pages.register(external, 'view', 'external-test.other', Component), /作用域/)
    assert.throws(() => pages.register(external, 'view', 'external-test.view', Component), /重复注册/)
    // A package the registry no longer lists as enabled cannot contribute either.
    pages.setPackages([builtin, { ...external, enabled: false }])
    assert.throws(() => pages.register(external, 'view', 'external-test.view', Component), /作用域/)
    pages.setPackages([builtin, external])
    off()
    pages.setError('external-test', '前端插件未注册其声明的页面。')
    assert.equal(pages.getSnapshot().errors['external-test'], '前端插件未注册其声明的页面。')
    pages.setError('external-test', '')
    assert.deepEqual(pages.getSnapshot().errors, {})
  } finally { await server.close() }
})

test('the page manager mounts enabled packages, remounts across scope changes and disposes on unload', async () => {
  const server = await createServer(serverOptions)
  try {
    const { PluginPagesStore } = await server.ssrLoadModule('/src/plugins/pages.ts')
    const { PluginPageManager } = await server.ssrLoadModule('/src/plugins/runtime.ts')
    const pages = new PluginPagesStore()
    let packages = []
    const api = { skillPackages: async () => ({ packages }) }
    const manager = new PluginPageManager(api, pages)
    try {
      const html = owner('html-test', 'external', 5, 'html')
      packages = [html, { ...owner('disabled-test', 'external', 6, 'html'), enabled: false }, { ...owner('unscoped-test', 'external', null, 'html') }]
      await manager.start()
      assert.deepEqual(pages.getSnapshot().pages.map(page => [page.owner, page.scope, page.id]), [['html-test', 5, 'view']])
      assert.equal(pages.getSnapshot().packages.length, 3)
      // A scope change is a different mount: the old contribution goes, the new one arrives.
      packages = [{ ...html, scope: 7 }]
      await manager.sync()
      assert.deepEqual(pages.getSnapshot().pages.map(page => [page.owner, page.scope]), [['html-test', 7]])
      // Disabling the package removes its pages.
      packages = [{ ...html, enabled: false }]
      await manager.sync()
      assert.equal(pages.getSnapshot().pages.length, 0)
      // A module that cannot be loaded is reported, and leaves no page behind.
      packages = [owner('broken-test', 'external', 8, 'react')]
      await manager.sync()
      assert.equal(pages.getSnapshot().pages.length, 0)
      assert.ok(pages.getSnapshot().errors['broken-test'])
    } finally {
      packages = []
      await manager.stop()
      assert.equal(pages.getSnapshot().pages.length, 0)
    }
  } finally { await server.close() }
})
