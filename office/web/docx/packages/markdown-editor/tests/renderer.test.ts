import { describe, expect, it } from 'vitest'
import { analyzeMarkdown } from '../src/markdown-adapter'
import { renderMarkdown } from '../src/renderer'
import { SAMPLE } from '../src/sample-doc'
const render = (source: string, interactive = true) => renderMarkdown(analyzeMarkdown(source), interactive)
describe('safe preview', () => {
  it('renders sample GFM, callouts, highlighting, KaTeX, and a Mermaid placeholder', () => {
    const { html, diagrams, snippets } = render(SAMPLE)
    for (const marker of ['<table>', '<del>', 'callout-note', 'data-task-offset', 'class="katex"', 'katex-display', 'hljs-keyword', 'data-copy', 'data-diagram']) expect(html).toContain(marker)
    expect(diagrams[0]).toContain('flowchart LR')
    expect(snippets[0]).toContain('def to_centimetres')
    expect(html).not.toContain('disabled')
    expect(render('- [x] example', false).html).toContain('disabled')
  })
  it('discards raw HTML, unsafe links and remote images while allowing navigation to safe URLs', () => {
    const src = ['<script>alert(42)</script>', '', '<img src=x onerror=alert(42)>', '', '[no](javascript:alert%281%29)', '[obfuscated](jav&#x61;script:alert%281%29)', '[yes](https://example.org/)', '![remote](https://example.org/x.png)', '', '```html', '<img src=x onerror=evil()>', '```'].join('\n')
    const { html } = render(src)
    expect(html).not.toMatch(/<script|<img|href="javascript|alert\(42\)/i)
    expect(html).toContain('https://example.org/')
    expect(html).toContain('noopener noreferrer')
    expect(html).toContain('图像：remote')
    expect(html).toContain('&lt;')
    expect(html).toContain('onerror') // Escaped code is still visible as author text.
  })
  it('keeps only the allowed embedded raster and blocks trusted KaTeX commands', () => {
    const { html } = render('![local](data:image/png;base64,AAAA) $\\href{javascript:alert(1)}{x}$')
    expect(html).toContain('<img src="data:image/png;base64,AAAA"')
    expect(html).not.toContain('href="javascript:')
  })
})
