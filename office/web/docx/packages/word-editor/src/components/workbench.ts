import { icon } from './icons'
const button = (name: string, label: string, shape: string, text = '', classes = '') => '<button type="button" data-command="' + name + '" class="tool ' + classes + '" title="' + label + '" aria-label="' + label + '">' + icon(shape) + (text ? '<span>' + text + '</span>' : '') + '</button>'
const group = (...items: string[]) => '<div class="ribbon-group">' + items.join('') + '</div>'
export function headerContent() {
  return [
    '<div class="topbar"><div class="identity"><img class="brand" src="' + new URL('../assets/word.svg', import.meta.url).href + '" alt=""><div class="identity-text"><span class="app-name">WORD 编辑器</span><input id="doc-title" aria-label="文档文件名" spellcheck="false"></div></div>',
    '<div class="top-actions"><span id="save-badge" class="save-badge" role="status"></span>',
    button('open','打开 .docx','folder','打开','with-text'), button('export','导出 .docx','download','导出 .docx','primary with-text'), '</div></div>',
    '<div class="ribbon" role="toolbar" aria-label="编辑工具栏">',
    group(button('outline','显示或隐藏大纲','panel'),button('new','新建文档','file'),button('sample','载入示例','page','载入示例','with-text')),
    group(button('undo','撤销','undo'),button('redo','重做','redo')),
    group('<select id="block-type" aria-label="段落样式"><option value="paragraph">正文</option><option value="h1">标题 1</option><option value="h2">标题 2</option><option value="h3">标题 3</option><option value="bullet">项目符号</option><option value="number">编号列表</option></select>',
      '<input id="font-size" type="number" min="6" max="96" step="0.5" aria-label="字号" title="字号（pt）" placeholder="11">'),
    group(button('bold','加粗','bold'),button('italic','斜体','italic'),button('underline','下划线','underline'),'<label class="color-tool" title="文字颜色">' + icon('color') + '<input type="color" id="font-color" value="#20252c" aria-label="文字颜色"></label>'),
    group(...[['left','左对齐'],['center','居中对齐'],['right','右对齐'],['justify','两端对齐'],['list','项目符号'],['numbers','编号列表']].map(([key,label]) => button(key,label,key))),
    group(button('table','插入表格','table'),button('image','插入图片','image'),button('search','查找替换','search')),
    '</div><div class="contextbar" id="table-tools" hidden><span>表格</span><button data-command="row-add">添加行</button><button data-command="col-add">添加列</button><button data-command="row-remove">删除行</button><button data-command="col-remove">删除列</button><button data-command="delete-block">删除表格</button></div>',
    '<div class="contextbar" id="image-tools" hidden><span>图片</span><button data-command="delete-block">删除图片</button></div>',
    '<div id="search-bar" class="search-bar" hidden><input id="query" placeholder="查找内容" aria-label="查找内容" />',
    '<span id="matches" aria-live="polite"></span>',button('previous','上一个匹配','up'),button('next','下一个匹配','down'),
    '<input id="replacement" placeholder="替换为" aria-label="替换为" /><button data-command="replace">替换</button><button data-command="replace-all">全部替换</button><label class="check"><input type="checkbox" id="match-case">区分大小写</label>',button('close-search','关闭查找','x'),'</div>',
    '<input type="file" accept=".docx" id="doc-file" aria-label="选择 DOCX 文件" hidden><input type="file" accept="image/png,image/jpeg,image/gif,image/bmp" id="image-file" aria-label="选择图片文件" hidden>',
  ].join('')
}
export function sidebarContent() {
  return '<div class="sidebar-head"><span>' + icon('outline') + '文档大纲</span>' + button('outline','收起大纲','panel') + '</div><nav id="outline" aria-label="文档大纲"></nav><details class="inspect"><summary>文档信息</summary><dl id="metadata"></dl></details>'
}
export function statusContent() {
  return '<div class="metrics"><span id="page-status"></span><span id="words"></span><span id="paragraphs"></span></div><div class="zoom"><span id="connection" role="status"></span>' + button('zoom-out','缩小','minus') + '<input type="range" id="zoom" min="50" max="150" step="5" value="100" aria-label="缩放比例">' + button('zoom-in','放大','plus') + '<button type="button" class="zoom-value" data-command="zoom-reset" title="重置缩放">100%</button></div>'
}
