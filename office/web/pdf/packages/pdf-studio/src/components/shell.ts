import { icons } from './icons';
import { labels } from '../annotations';
import type { Tool } from '../state';
export type Icon = keyof typeof icons;
export function button(id: string, icon: Icon, label: string, text = '', attrs = '', variant = '') {
  return '<button type="button" class="button ' + variant + '" id="' + id + '" aria-label="' + label + '" title="' + label + '" ' + attrs + '>' + icons[icon] + (text ? '<span>' + text + '</span>' : '') + '</button>';
}
const tools: [Tool, Icon][] = [['select','mouse-pointer-2'], ['highlight','highlighter'], ['box','square'], ['arrow','move-up-right'], ['pen','pen-line'], ['text','type'], ['note','sticky-note']];
export function shell() {
  return [
  '<header class="topbar"><div class="brand"><span class="brand-icon">' + icons['file-text'] + '</span><strong>PDF Studio</strong></div><div class="document-name"><span id="filename">未打开文档</span><i id="dirty" hidden title="有未导出的更改"></i></div><div class="top-actions">',
  button('sample','file-text','载入示例','载入示例','','secondary'), button('open','folder-open','打开 PDF','打开 PDF','','secondary'), button('export','download','导出 PDF','导出 PDF','data-doc','primary'), button('theme','moon','切换深色主题','','aria-pressed="false"','theme'),
  '</div></header><nav class="toolbar" aria-label="PDF 工具"><div class="tool-group">',
  button('sidebar-toggle','panel-left','切换左栏','','aria-expanded="true"'), button('undo','undo-2','撤销','','data-doc'), button('redo','redo-2','重做','','data-doc'), '</div><div class="tool-group draw-tools" role="group" aria-label="批注工具">',
  tools.map(([tool,icon]) => button('tool-'+tool,icon,labels[tool],'','data-doc data-tool="'+tool+'" aria-pressed="'+(tool==='select')+'"')).join(''),
  '</div><div class="tool-group">', button('rotate','rotate-cw','顺时针旋转 90°','','data-doc'), button('delete','trash-2','删除当前页','','data-doc'), button('merge','files','追加合并 PDF','','data-doc'), button('split','scissors','按页提取 PDF','','data-doc'),
  '</div><div class="tool-group toolbar-end">', button('search','search','全文搜索','','data-doc aria-expanded="false"'), '<span class="divider"></span>', button('zoom-out','minus','缩小','','data-doc'), '<output id="zoom-value">—</output>', button('zoom-in','plus','放大','','data-doc'), button('zoom-fit','scan','适合视口','','data-doc'),
  '</div></nav><div class="workspace"><aside id="sidebar" aria-label="文档导航"><div class="tabs" role="tablist">', button('tab-pages','panels-top-left','页面','页面','role="tab" aria-selected="true" aria-controls="sidebar-body"'), button('tab-outline','list-tree','目录','目录','role="tab" aria-selected="false" aria-controls="sidebar-body"'), button('tab-marks','message-square-text','批注','批注','role="tab" aria-selected="false" aria-controls="sidebar-body"'),
  '</div><div class="sidebar-heading"><strong id="sidebar-title">文档页面</strong><span id="sidebar-count"></span></div><div id="sidebar-body" role="tabpanel" aria-labelledby="tab-pages"></div><div class="page-tools" id="page-tools">', button('move-up','chevron-up','向前移动当前页','','data-doc'), button('move-down','chevron-down','向后移动当前页','','data-doc'), '</div></aside>',
  '<section class="viewport" aria-label="PDF 阅读区"><div class="viewport-meta"><div class="viewport-label">' + icons['file-text'] + '<span id="view-label">文档视图</span></div><div class="page-nav">', button('prev','chevron-left','上一页','','data-doc'), '<span id="page-number" aria-label="当前页">—</span>', button('next','chevron-right','下一页','','data-doc'), '</div></div>',
  '<div id="searchbar" class="searchbar" role="search" hidden>' + icons.search + '<input id="query" aria-label="搜索文档" placeholder="搜索文档" maxlength="256"><output id="search-results" aria-live="polite"></output>', button('match-prev','chevron-up','上一个结果'), button('match-next','chevron-down','下一个结果'), button('search-close','x','关闭搜索'), '</div>',
  '<div id="scroller"><div class="stage"><div id="empty"><span class="empty-icon">' + icons['file-text'] + '</span><h1>打开 PDF</h1><p>未打开文档</p>' + button('empty-open','folder-open','选择 PDF','选择 PDF','','primary') + '</div><div id="paper" hidden><canvas id="page-canvas"></canvas><div id="page-text" class="textLayer"></div><div id="matches"></div><canvas id="annotation-layer" aria-label="批注层"></canvas></div></div></div></section></div>',
  '<footer class="statusbar"><span class="status-dot"></span><span id="status" role="status" aria-live="polite">就绪</span><span class="status-right"><span id="footer-pages">0 页</span><i></i><span>本地工作台</span></span></footer>',
  '<input id="file" type="file" accept=".pdf,application/pdf" hidden><input id="merge-file" type="file" accept=".pdf,application/pdf" multiple hidden>',
  '<dialog id="text-dialog" aria-labelledby="text-heading"><form><h2 id="text-heading">文字批注</h2><textarea id="mark-text" aria-label="批注内容" rows="4" maxlength="400" required></textarea><div class="dialog-actions"><button class="button secondary" type="button" data-close="text-dialog">取消</button><button class="button primary" type="submit">保存批注</button></div></form></dialog>',
  '<dialog id="split-dialog" aria-labelledby="split-heading"><form><h2 id="split-heading">按页提取</h2><label for="ranges">页码范围</label><input id="ranges" placeholder="1-3,5" required><p class="form-error" id="range-error" role="alert"></p><div class="dialog-actions"><button class="button secondary" type="button" data-close="split-dialog">取消</button><button class="button primary" type="submit">下载 PDF</button></div></form></dialog>',
  ].join('');
}

