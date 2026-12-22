import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { gzipSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const dsh = (path: string): string => fileURLToPath(new URL(`./src/dsh/${path}`, import.meta.url))
const backend = process.env.AGENT_BACKEND ?? 'http://127.0.0.1:41201'

export default defineConfig({
  base: '/agent/',
  worker: {
    format: 'es',
    // Micromark's browser entity decoder needs a DOM. Use the same package's
    // DOM-free entry in module workers only.
    plugins: () => [{
      name: 'worker-entities',
      enforce: 'pre',
      resolveId(id) {
        if (id === 'decode-named-character-reference') {
          return fileURLToPath(import.meta.resolve(id))
        }
      },
    }],
  },
  plugins: [react(), {
    name: 'precompress-web-assets',
    apply: 'build',
    // Vite rewrites dynamic import dependencies late in generateBundle.
    // Compress the bytes that were actually written, including those rewrites.
    writeBundle(options, bundle) {
      if (!options.dir) return
      for (const fileName of Object.keys(bundle)) {
        if (!/^assets\/.+\.(js|css|svg)$/.test(fileName)) continue
        const target = join(options.dir, fileName)
        const source = readFileSync(target)
        if (source.length < 1024) continue
        const gzip = gzipSync(source, { level: 9 })
        if (gzip.length < source.length) writeFileSync(target + '.gz', gzip)
      }
    },
  }],
  resolve: {
    dedupe: ['react', 'react-dom', '@xyflow/react'],
    alias: {
      '@deepseek-ai/dsh-client-ui-primitives': dsh('ui-primitives/index.ts'),
      '@deepseek-ai/dsh-client-store': dsh('store/index.ts'),
      '@deepseek-ai/dsh-util-workspace-path': dsh('workspace-path/index.ts'),
    },
  },
  server: {
    proxy: {
      '/api/session/uploadFileBinary': backend,
      '/agent/tasks': backend,
      '/api/blueprint': backend,
      '/api/daily-report': backend,
      '/agent/ssh': { target: backend, ws: true },
      '/agent/sessions': backend,
      '/agent/info': backend,
      '/agent/settings': backend,
      '/agent/plugins': backend,
      '/agent/skill-packages': backend,
      '/agent/skill-page-sdk.js': backend,
      '/agent/workspace/files': backend,
      '/agent/commands': backend,
      '/agent/notes': backend,
      '/agent/memories': backend,
      '/agent/workspaces': backend,
      '/agent/models': backend,
      '/agent/workflow-drafts': backend,
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 4096,
  },
})
