import DOMPurify from 'dompurify'

export type Theme = 'light' | 'dark'
let nextDiagramId = 0
let queue = Promise.resolve<void>(undefined)
const forbiddenConfig = /(?:^\s*---\s*(?:\r?\n|$)|%%\s*\{)/

// Mermaid uses global configuration and a shared temporary document; serialize renders.
export function renderDiagram(source: string, theme: Theme): Promise<string> {
  const task = queue.then(async () => {
    if (source.length > 40_000 || forbiddenConfig.test(source)) throw new Error('图表过长，或包含不允许的配置指令')
    const { default: mermaid } = await import('mermaid')
    mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', htmlLabels: false,
      logLevel: 'fatal', maxEdges: 300, maxTextSize: 40_000, theme: theme === 'dark' ? 'dark' : 'neutral',
      fontFamily: 'system-ui, sans-serif', suppressErrorRendering: true })
    if (!await mermaid.parse(source, { suppressErrors: true })) throw new Error('Mermaid 语法不完整或无效')
    const { svg } = await mermaid.render('md-diagram-' + ++nextDiagramId, source)
    const fragment = DOMPurify.sanitize(svg, { USE_PROFILES: { svg: true, svgFilters: true },
      FORBID_TAGS: ['foreignObject', 'image', 'script', 'a', 'animate', 'animateMotion', 'set'],
      RETURN_DOM_FRAGMENT: true })
    const root = fragment.querySelector('svg')
    if (!root) throw new Error('图表未能生成 SVG')
    // Only internal fragment references are permitted, including CSS marker/filter URLs.
    const externalCss = (value: string) => /@import\b|\\|url\s*\(\s*(?!["']?#[-\w.:]+["']?\s*\))/i.test(value.replace(/\/\*[\s\S]*?\*\//g, ''))
    for (const style of root.querySelectorAll('style')) if (externalCss(style.textContent ?? '')) style.remove()
    for (const node of [root, ...root.querySelectorAll('*')]) {
      for (const attr of [...node.attributes]) {
        if ((attr.localName === 'href' && !/^#[-\w.:]+$/.test(attr.value)) ||
          ((attr.name === 'style' || /url/i.test(attr.value)) && externalCss(attr.value))) node.removeAttributeNode(attr)
      }
    }
    return root.outerHTML
  })
  queue = task.then(() => undefined, () => undefined)
  return task
}
export async function fillDiagrams(root: ParentNode, sources: readonly string[], theme: Theme, signal?: AbortSignal) {
  // Queue one at a time, so stale documents do not enqueue their remaining diagrams.
  for (const figure of root.querySelectorAll<HTMLElement>('[data-diagram][aria-busy]')) {
    if (signal?.aborted) return
    const slot = figure.querySelector<HTMLElement>('.diagram-status')!
    try {
      const svg = await renderDiagram(sources[Number(figure.dataset.diagram)], theme)
      if (!signal?.aborted) { slot.className = 'diagram-image'; slot.innerHTML = svg }
    } catch (error) {
      if (!signal?.aborted) {
        slot.className = 'diagram-status diagram-error'
        slot.textContent = error instanceof Error && /^图表|^Mermaid 语法/.test(error.message) ? error.message : '无法渲染此 Mermaid 图表，请检查语法。'
      }
    } finally {
      if (!signal?.aborted) figure.removeAttribute('aria-busy')
    }
  }
}
