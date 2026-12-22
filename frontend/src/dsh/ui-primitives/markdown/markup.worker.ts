import { parseGfmWithMath } from './parse.ts'

self.onmessage = async ({ data: { id, kind, text, lang } }) => {
  try {
    const value = kind === 'markdown'
      ? parseGfmWithMath(text)
      : await (await import('./highlight.ts')).highlightAsync(text, lang)
    self.postMessage({ id, value })
  } catch {
    self.postMessage({ id, failed: true })
  }
}
