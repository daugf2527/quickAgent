import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'

test('page transports isolate owners and share the iframe request contract', async () => {
  const server = await createServer({ root: fileURLToPath(new URL('../', import.meta.url)), configFile: fileURLToPath(new URL('../vite.config.ts', import.meta.url)), server: { middlewareMode: true, hmr: false }, optimizeDeps: { noDiscovery: true, entries: [], include: [] }, appType: 'custom' })
  try {
    const { createPluginHost } = await server.ssrLoadModule('/src/plugins/host.ts')
    const calls = []
    const api = {
      pluginSession: async (...args) => { calls.push(['session', ...args]) },
      pluginService: async (...args) => { calls.push(['service', ...args]) },
      skillTool: async (...args) => { calls.push(['tool', ...args]) },
    }
    const ppt = createPluginHost(api, { id: 'ppt-master', scope: 3, enabled: true, tools: ['ppt-master__read'] })
    const other = createPluginHost(api, { id: 'other', scope: 4, enabled: true, tools: ['other__read'] })
    // The owner's own scope always wins over anything the page passes in.
    await ppt.session('prompt', { task_id: 'task-ppt', prompt: '改标题', package_scope: 999, method: 'general' })
    await other.session('open')
    await ppt.service('project', { project_id: 7 })
    assert.deepEqual(calls[0], ['session', 'ppt-master', { task_id: 'task-ppt', prompt: '改标题', package_scope: 3, method: 'prompt' }])
    assert.equal(calls[1][1], 'other')
    assert.equal(calls[2][2].method, 'project')
    await ppt.models()
    assert.deepEqual(calls[3], ['session', 'ppt-master', { method: 'models', package_scope: 3 }])
    await assert.rejects(ppt.session('run_program'), /方法不可用/)
    await assert.rejects(ppt.service('call'), /方法不可用/)
    await assert.rejects(ppt.callTool('other__read'), /不属于/)
  } finally { await server.close() }
})
