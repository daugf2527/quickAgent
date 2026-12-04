import { defineConfig } from 'vite'
const server = { host: '127.0.0.1', proxy: { '/api': 'http://127.0.0.1:8081' } }
export default defineConfig({ base: './', server, preview: server, build: { cssCodeSplit: false } })
