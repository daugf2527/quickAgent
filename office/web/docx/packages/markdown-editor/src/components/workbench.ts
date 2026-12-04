import { createWorkbench } from '@quick-editor/core/shell'
import { icons } from './icons'
export type ViewMode = 'edit' | 'split' | 'preview'
type Icon = keyof typeof icons
const icon = (name: Icon) => `<span class="icon" aria-hidden="true">${icons[name]}</span>`
const button = (id: string, label: string, image: Icon, text = '', shortcut = '') =>
  `<button type="button" data-command="${id}" title="${label}${shortcut ? ' · ' + shortcut : ''}" aria-label="${label}">${icon(image)}${text ? `<span>${text}</span>` : ''}</button>`
export function buildWorkbench(root: HTMLElement) {
  const { header, canvas, sidebar, status } = createWorkbench(root)
  header.innerHTML = `
    <div class="topbar">
      <div class="identity"><img src="${import.meta.env.BASE_URL}markdown.svg" alt="" width="32" height="32">
        <div><div class="app-name">Markdown 编辑器</div><div class="filename"><span data-title></span><span class="dirty-dot" hidden></span></div></div>
      </div>
      <div class="mode-group" role="group" aria-label="视图模式">
        ${button('edit', '编辑', 'pencil-line', '编辑')}${button('split', '分屏', 'columns-2', '分屏')}${button('preview', '预览', 'eye', '预览')}
      </div>
      <div class="file-actions" role="group" aria-label="文件">
        ${button('new', '新建文档', 'file-plus')}${button('open', '打开文件', 'folder-open')}
        ${button('sample', '载入示例', 'book-open-text')}${button('theme', '切换主题', 'moon')}
        <details class="export-menu"><summary title="导出">${icon('arrow-down-to-line')}<span>导出</span>${icon('chevron-down')}</summary>
          <div class="export-items">${button('export-md', '导出 Markdown', 'arrow-down-to-line', 'Markdown (.md)', 'Ctrl+S')}
          ${button('export-html', '导出 HTML', 'file-code', 'HTML (.html)')}</div>
        </details>
      </div>
    </div>
    <div class="formatbar" role="toolbar" aria-label="编辑工具">
      <div class="tool-group">${button('outline', '切换大纲', 'panel-left')}</div>
      <div class="tool-group">${button('undo', '撤销', 'undo-2', '', 'Ctrl+Z')}${button('redo', '重做', 'redo-2', '', 'Ctrl+Shift+Z')}</div>
      <div class="tool-group">
        ${button('bold', '加粗', 'bold', '', 'Ctrl+B')}${button('italic', '斜体', 'italic', '', 'Ctrl+I')}
        ${button('strike', '删除线', 'strikethrough', '', 'Ctrl+Shift+X')}${button('inline-code', '行内代码', 'code')}
        ${button('link', '链接', 'link-2', '', 'Ctrl+K')}${button('code-block', '代码块', 'code-xml')}
      </div>
      <div class="tool-group">
        <details class="heading-menu"><summary title="标题" aria-label="标题">${icon('heading')}${icon('chevron-down')}</summary>
          <div class="heading-items">${[1,2,3,4,5,6].map(n => `<button type="button" data-command="h${n}">${n} 级标题</button>`).join('')}</div>
        </details>
        ${button('list', '无序列表', 'list')}${button('ordered', '有序列表', 'list-ordered')}
        ${button('task', '任务列表', 'list-checks')}${button('table', '表格', 'table-2')}
      </div>
      <div class="tool-group tool-end">${button('search', '查找替换', 'search', '查找', 'Ctrl+F / Ctrl+H')}</div>
    </div>
    <div class="searchbar" role="search" aria-label="查找替换" hidden>
      <input type="search" aria-label="查找内容" placeholder="查找" data-query>
      <output data-matches aria-live="polite">0 / 0</output>
      ${button('previous', '上一处', 'chevron-up')}${button('next', '下一处', 'chevron-down')}
      <label class="case-toggle"><input type="checkbox" data-case> 区分大小写</label>
      <input type="text" aria-label="替换为" placeholder="替换为" data-replacement>
      <button type="button" data-command="replace">替换</button><button type="button" data-command="replace-all">全部替换</button>
      ${button('close-search', '关闭查找', 'x')}
    </div>
    <input type="file" accept=".md,.markdown,.txt" data-open hidden>
  `
  sidebar.innerHTML = `
    <div class="pane-header">${icon('list')}<h2>文档大纲</h2><span class="outline-count" data-outline-count></span></div>
    <nav class="outline-list" aria-label="文档大纲"></nav>`
  canvas.innerHTML = `
    <section class="source-pane" aria-label="编辑区">
      <div class="pane-header">${icon('code-xml')}<h2>Markdown 源码</h2><span class="pane-meta">纯文本</span>${button('wrap', '自动换行', 'wrap-text')}</div>
      <div class="source-body"><div class="gutter" aria-hidden="true"><div></div></div>
        <textarea aria-label="Markdown 源码" wrap="soft" spellcheck="false" autocapitalize="off" autocomplete="off" placeholder="开始写作…"></textarea><div class="source-measure" aria-hidden="true"></div>
      </div>
    </section>
    <section class="preview-pane" aria-label="预览区">
      <div class="pane-header">${icon('eye')}<h2>渲染预览</h2><span class="pane-meta">Markdown</span></div>
      <div class="preview-scroll" tabindex="0"><article class="md-prose"></article></div>
    </section>
  `
  status.innerHTML = `<div class="status-left"><span class="status-doc" role="status"></span><span class="status-stats"></span></div>
    <div class="status-right"><span class="status-cursor"></span><span class="status-encoding"></span></div>`
  const query = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!
  return { root, header, canvas, sidebar, status, query, button: (id: string) => query<HTMLButtonElement>(`button[data-command="${id}"]`),
    sourcePane: query<HTMLElement>('.source-pane'), previewPane: query<HTMLElement>('.preview-pane'), source: query<HTMLTextAreaElement>('textarea'),
    gutter: query<HTMLDivElement>('.gutter'), lineNumbers: query<HTMLDivElement>('.gutter > div'), preview: query<HTMLDivElement>('.preview-scroll'), article: query<HTMLElement>('.md-prose'),
    outline: query<HTMLElement>('.outline-list'), finder: query<HTMLDivElement>('.searchbar'), search: query<HTMLInputElement>('[data-query]'),
    replacement: query<HTMLInputElement>('[data-replacement]'), caseSensitive: query<HTMLInputElement>('[data-case]'), file: query<HTMLInputElement>('[data-open]') }
}
export function updateThemeButton(button: HTMLButtonElement, dark: boolean) {
  button.innerHTML = icon(dark ? 'sun' : 'moon')
  button.setAttribute('aria-pressed', String(dark))
  button.title = dark ? '切换为浅色' : '切换为深色'
}
