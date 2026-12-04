import type { Element, ElementContent, Root } from 'hast'
import { toHast, type Handler } from 'mdast-util-to-hast'
import { toHtml } from 'hast-util-to-html'
import { unified } from 'unified'
import rehypeKatex from 'rehype-katex'
import hljs from 'highlight.js/lib/core'
import bash from 'highlight.js/lib/languages/bash'
import css from 'highlight.js/lib/languages/css'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import markdown from 'highlight.js/lib/languages/markdown'
import python from 'highlight.js/lib/languages/python'
import rust from 'highlight.js/lib/languages/rust'
import typescript from 'highlight.js/lib/languages/typescript'
import xml from 'highlight.js/lib/languages/xml'
import yaml from 'highlight.js/lib/languages/yaml'
import type { MarkdownDocument } from './markdown-adapter'

for (const [name, language] of Object.entries({ bash, css, javascript, json, markdown, python, rust, typescript, xml, yaml })) {
  hljs.registerLanguage(name, language)
}
const math = unified().use(rehypeKatex, { trust: false, maxExpand: 500, maxSize: 50 }).freeze()
const text = (value: string): ElementContent => ({ type: 'text', value })
const el = (tagName: string, properties: Element['properties'], children: ElementContent[] = []): Element =>
  ({ type: 'element', tagName, properties, children })
const presets = { NOTE: '说明', TIP: '提示', IMPORTANT: '重要', WARNING: '注意', CAUTION: '警告' } as const
export interface Preview { html: string; diagrams: string[]; snippets: string[] }

export function renderMarkdown(doc: MarkdownDocument, interactive = true): Preview {
  const diagrams: string[] = [], snippets: string[] = []
  const code: Handler = (_state, node) => {
    if (node.type !== 'code') throw new Error('Expected code node')
    const lang = node.lang?.toLowerCase() ?? ''
    if (lang === 'mermaid') {
      const index = diagrams.push(node.value) - 1
      return el('figure', { className: ['diagram'], dataDiagram: index, ariaBusy: 'true' }, [
        el('figcaption', {}, [text('Mermaid')]), el('p', { className: ['diagram-status'] }, [text('正在渲染图表…')]),
      ])
    }
    const index = snippets.push(node.value) - 1
    // The only raw HTML originates from highlight.js, which escapes the source text.
    const body: ElementContent = lang && hljs.getLanguage(lang) && node.value.length < 100_000
      ? { type: 'raw', value: hljs.highlight(node.value, { language: lang, ignoreIllegals: true }).value }
      : text(node.value)
    return el('div', { className: ['code-block'] }, [el('div', { className: ['code-bar'] }, [
      el('span', {}, [text(node.lang || '纯文本')]), ...(interactive ? [el('button', { type: 'button', dataCopy: index, ariaLabel: '复制代码' }, [text('复制')])] : []),
    ]), el('pre', {}, [el('code', { className: ['hljs'] }, [body])])])
  }
  // Raw author HTML is discarded by toHast; it never reaches the serializer.
  const tree = toHast(doc.root, { handlers: { code }, allowDangerousHtml: false }) as Root
  function sanitize(element: Element) {
    const p = element.properties
    if (element.tagName === 'a') {
      const url = String(p.href ?? '')
      if (!/^(?:#[^\s]*|https?:\/\/[^\s]+|mailto:[^\s]+)$/i.test(url)) delete p.href
      else if (!url.startsWith('#')) { p.target = '_blank'; p.rel = ['noopener', 'noreferrer'] }
    } else if (element.tagName === 'img') {
      // A Markdown file cannot initiate external image requests or load SVG payloads.
      if (!/^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/=]+$/i.test(String(p.src ?? ''))) {
        element.tagName = 'span'; element.properties = { className: ['image-fallback'] }
        element.children = [text(p.alt ? '图像：' + p.alt : '图像')]
      }
    } else if (element.tagName === 'blockquote') {
      const para = element.children.find(n => n.type === 'element')
      const first = para?.children[0]
      const marker = first?.type === 'text' && /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\](?:[ \t]*\n|[ \t]*$)/i.exec(first.value)
      if (para && first && marker && first.type === 'text') {
        const key = marker[1].toUpperCase() as keyof typeof presets
        first.value = first.value.slice(marker[0].length)
        element.properties.className = ['callout', 'callout-' + key.toLowerCase()]
        element.children.unshift(el('p', { className: ['callout-label'] }, [text(presets[key])]))
      }
    } else if (element.tagName === 'li' && typeof p.dataTaskOffset === 'number') {
      const paragraph = element.children.find((n): n is Element => n.type === 'element' && n.tagName === 'p')
      const input = (paragraph?.children ?? element.children).find(n => n.type === 'element' && n.tagName === 'input')
      if (interactive && input?.type === 'element') {
        input.properties.disabled = false
        input.properties.ariaLabel = '切换任务：' + (paragraph?.children ?? element.children)
          .filter(c => c.type === 'text').map(c => c.value).join('').trim().slice(0, 80)
      }
    }
    for (const child of element.children) if (child.type === 'element') sanitize(child)
  }
  for (const child of tree.children) if (child.type === 'element') sanitize(child)
  math.runSync(tree)
  return { html: toHtml(tree, { allowDangerousHtml: true }), diagrams, snippets }
}
