import type { TextDoc } from '@quick-editor/core'
import exportCss from './styles/prose.css?inline'
import { fillDiagrams, type Theme } from './diagrams'
import { renderMarkdown } from './renderer'
import type { MarkdownDocument } from './markdown-adapter'

export type LineEnding = '\n' | '\r\n' | '\r'
export interface FileFormat { eol: LineEnding; bom: boolean }
export const defaultFormat: FileFormat = { eol: '\n', bom: false }
export function decodeFile(name: string, bytes: ArrayBuffer): { doc: TextDoc; format: FileFormat } {
  const raw = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
  const bom = raw.startsWith('\uFEFF')
  const value = bom ? raw.slice(1) : raw
  const eol = /\r\n|\r|\n/.exec(value)?.[0] as LineEnding | undefined
  return { doc: { title: name, text: value.replace(/\r\n|\r/g, '\n') }, format: { bom, eol: eol ?? '\n' } }
}
export function encodeFile(text: string, format: FileFormat) {
  return (format.bom ? '\uFEFF' : '') + text.replace(/\n/g, format.eol)
}
export function download(title: string, extension: 'md' | 'html', contents: string) {
  const blob = new Blob([contents], { type: extension === 'md' ? 'text/markdown;charset=utf-8' : 'text/html;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url; a.download = (title.replace(/\.(?:markdown|md|txt)$/i, '') || '未命名') + '.' + extension
  document.body.append(a); a.click(); a.remove()
  setTimeout(() => URL.revokeObjectURL(url), 30_000)
}

let mathStyles: Promise<string> | undefined
async function inlineMathStyles() {
  const blocks = [...document.styleSheets].flatMap(sheet => {
    let rules: CSSRule[]
    try { rules = [...sheet.cssRules] } catch { return [] }
    return rules.filter(rule => /KaTeX_|\.katex\b/.test(rule.cssText)).map(rule => ({ rule, base: sheet.href ?? document.baseURI }))
  })
  if (!blocks.length) throw new Error('未找到本地 KaTeX 样式')
  return (await Promise.all(blocks.map(async ({ rule, base }) => {
    if (!(rule instanceof CSSFontFaceRule)) return rule.cssText
    const source = rule.style.getPropertyValue('src')
    const woff2 = /url\("?([^"()]+)"?\)\s*format\("?woff2"?\)/.exec(source)?.[1]
    if (!woff2) throw new Error('未找到本地公式字体')
    let data = woff2
    if (!/^data:font\/woff2;base64,[A-Za-z0-9+/=]+$/.test(woff2)) {
      const url = new URL(woff2, base)
      if (url.origin !== location.origin) throw new Error('公式字体不是同源资源')
      const response = await fetch(url)
      if (!response.ok) throw new Error('读取公式字体失败')
      const bytes = new Uint8Array(await response.arrayBuffer())
      data = 'data:font/woff2;base64,' + btoa(Array.from(bytes, byte => String.fromCharCode(byte)).join(''))
    }
    const descriptors = Array.from(rule.style).filter(key => key !== 'src').map(key => key + ':' + rule.style.getPropertyValue(key))
    return '@font-face{' + descriptors.join(';') + ';src:url("' + data + '") format("woff2");}'
  }))).join('\n')

}
export async function standaloneHtml(title: string, doc: MarkdownDocument, theme: Theme) {
  const article = document.createElement('article')
  article.className = 'md-prose standalone'
  const { html, diagrams } = renderMarkdown(doc, false)
  article.innerHTML = html
  const math = article.querySelector('.katex') ? (mathStyles ??= inlineMathStyles().catch(error => { mathStyles = undefined; throw error })) : ''
  const [css] = await Promise.all([math, fillDiagrams(article, diagrams, theme)])
  const h = document.createElement('title'); h.textContent = title
  return ['<!doctype html><html lang="zh-CN" data-theme="' + theme + '"><head><meta charset="utf-8">',
    '<meta name="viewport" content="width=device-width,initial-scale=1">',
    '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; font-src data:; img-src data:; base-uri \'none\'; form-action \'none\'">',
    h.outerHTML, '<style>' + exportCss + '\n' + css + '</style></head><body class="export-page">', article.outerHTML, '</body></html>'].join('\n')
}
