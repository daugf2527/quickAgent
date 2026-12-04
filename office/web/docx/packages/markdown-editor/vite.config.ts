import { defineConfig } from 'vite'
const http = { host: '127.0.0.1', port: 5174, strictPort: true }
export default defineConfig({ base: './', server: http, preview: { ...http, port: 4174 }, build: { cssCodeSplit: false } })
