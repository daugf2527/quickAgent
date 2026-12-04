import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { defineConfig, normalizePath } from 'vite';
import { viteStaticCopy } from 'vite-plugin-static-copy';
const require = createRequire(import.meta.url);
const pdfjs = dirname(require.resolve('pdfjs-dist/package.json'));
const proxy = { '/api': process.env.PDF_API_TARGET || 'http://127.0.0.1:8082' };
export default defineConfig({
  base: './',
  build: { cssCodeSplit: false, assetsInlineLimit: 0, chunkSizeWarningLimit: 900 },
  server: { proxy }, preview: { proxy },
  plugins: [viteStaticCopy({ targets: [
    ...['cmaps', 'standard_fonts', 'wasm', 'LICENSE'].map(name => ({ src: normalizePath(join(pdfjs, name)), dest: 'pdfjs' })),
    { src: normalizePath(join(dirname(require.resolve('@fontsource/noto-sans-sc/400.css')), 'LICENSE')), dest: 'licenses', rename: 'noto-sans-sc.txt' },
    { src: normalizePath(join(dirname(require.resolve('lucide-static/package.json')), 'LICENSE')), dest: 'licenses', rename: 'lucide.txt' },
  ] })],
});
