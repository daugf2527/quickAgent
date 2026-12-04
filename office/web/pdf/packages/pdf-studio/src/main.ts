import { connectStudio, fetchStudioFile, preview } from './quickagent-preview';
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { button, shell } from './components/shell';
import { icons } from './components/icons';
import { appearances, labels, Overlay, warmText } from './annotations';
import { download, pdfRequest, releaseUpload, samplePdf, withUploads, type UploadSource } from './api-client';
import { openPdf, openPdfUrl, paintThumb, searchPdf, Viewer, type Hit, type ReadStats } from './pdf-viewer';
import { addMark, editMark, History, initialPages, move, parseRanges, remove, removeMark, rotate, type Mark, type Page, type Tool } from './state';

const by = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
by('studio').innerHTML = shell();
const buttonBy = (id: string) => by<HTMLButtonElement>(id);
const on = (id: string, fn: () => void) => buttonBy(id).addEventListener('click', fn);
const enabled = (id: string, yes: boolean) => { buttonBy(id).disabled = !yes; };
const paper = by('paper'), scroller = by('scroller'), side = by('sidebar-body'), query = by<HTMLInputElement>('query');
const viewer = new Viewer(paper, by<HTMLCanvasElement>('page-canvas'), by('page-text'), by('matches'));
interface Source extends UploadSource { pdf: PDFDocumentProxy; filename: string; stats: ReadStats }
interface Draft { source: Source; pages: readonly Page[] }
type Tab = 'pages' | 'outline' | 'marks';
let history: History<Draft> | undefined, exported: Draft | undefined, shown: Source | undefined;
let selected = 1, zoom: number | 'fit' = 'fit', tool: Tool = 'select', tab: Tab = 'pages';
let busy = false, drag: number | undefined, sideGeneration = 0, searchGeneration = 0;
let hits: Hit[] = [], hitIndex = 0, pendingText: { source: number; mark: Extract<Mark, { text: string }>; edit: boolean } | undefined;
let paintedKey = '';
const sources = new Set<Source>();
function releaseSources(all = false) {
  const values = all ? [] : history?.values() ?? [];
  const retained = new Set(values.map(value => value.source));
  if (exported && !values.includes(exported)) exported = undefined;
  for (const source of sources) if (!retained.has(source)) {
    sources.delete(source);
    releaseUpload(source);
    void source.pdf.destroy().catch(() => {});
  }
}
window.addEventListener('pagehide', event => { if (!event.persisted) releaseSources(true); });
const doc = () => history?.current;
const page = () => doc()?.pages.find(p => p.source === selected);
const onPage = () => doc()?.pages.findIndex(p => p.source === selected) ?? -1;
const stem = (name: string) => name.replace(/\.pdf$/i, '');
function status(message: string, error = false) { by('status').textContent = message; by('status').classList.toggle('error', error); }
function handle(error: unknown) { status(error instanceof Error ? error.message : String(error), true); }
async function work(message: string, perform: () => Promise<void>) {
  if (busy) return;
  busy = true; sync(); status(message);
  try { await perform(); } catch (error) { handle(error); } finally { busy = false; sync(); }
}
function setTheme(theme: string) {
  const dark = theme === 'dark';
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  const name = dark ? '切换浅色主题' : '切换深色主题';
  const node = buttonBy('theme');
  node.innerHTML = icons[dark ? 'sun' : 'moon']; node.title = name; node.setAttribute('aria-label', name); node.setAttribute('aria-pressed', String(dark));
}
let theme = 'light';
try { theme = localStorage.getItem('pdf-studio-theme') ?? 'light'; } catch { /* Storage may be disabled in a host iframe. */ }
setTheme(theme);
on('theme', () => { theme = theme === 'dark' ? 'light' : 'dark'; setTheme(theme); try { localStorage.setItem('pdf-studio-theme', theme); } catch { /* Optional preference. */ } });

const thumbs = new Map<number, { root: HTMLDivElement; select: HTMLButtonElement; title: HTMLElement; badge: HTMLElement; canvas: HTMLCanvasElement; key: string; page: Page }>();
const visibleThumbs = new Set<HTMLElement>();
let activeThumbs = 0;
function scheduleThumbs() {
  const source = doc()?.source;
  if (!source || paper.dataset.ready !== 'true') return;
  for (const root of visibleThumbs) {
    if (activeThumbs >= 2) break;
    const item = thumbs.get(Number(root.dataset.source));
    if (!item || item.root !== root || item.canvas.dataset.started) continue;
    const canvas = item.canvas;
    canvas.dataset.started = 'true';
    activeThumbs++;
    void paintThumb(source.pdf, item.page, canvas)
      .catch(error => { if (sources.has(source) && canvas.isConnected) handle(error); })
      .finally(() => { activeThumbs--; scheduleThumbs(); });
  }
}
const observer = new IntersectionObserver(entries => {
  for (const { target, isIntersecting } of entries) {
    const root = target as HTMLElement;
    if (thumbs.get(Number(root.dataset.source))?.root !== root) continue;
    if (isIntersecting) visibleThumbs.add(root); else visibleThumbs.delete(root);
  }
  scheduleThumbs();
}, { root: side, rootMargin: '120px' });
function makeThumb(p: Page) {
  const root = document.createElement('div'); root.className = 'thumb'; root.dataset.source = String(p.source); root.draggable = !preview;
  root.innerHTML = '<span class="grip" aria-hidden="true">' + icons['grip-vertical'] + '</span><button type="button" class="thumb-select"><span class="thumb-preview"><canvas></canvas></span><span class="thumb-label"><b></b><small></small></span></button>';
  const select = root.querySelector('button')!, title = root.querySelector('b')!, badge = root.querySelector('small')!, canvas = root.querySelector('canvas')!;
  select.onclick = () => selectPage(p.source);
  root.ondragstart = event => { drag = p.source; event.dataTransfer?.setData('text/plain', String(p.source)); if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move'; };
  root.ondragend = () => { drag = undefined; root.classList.remove('drop-before'); };
  root.ondragover = event => { if (drag !== undefined && drag !== p.source) { event.preventDefault(); root.classList.add('drop-before'); } };
  root.ondragleave = () => root.classList.remove('drop-before');
  root.ondrop = event => { event.preventDefault(); root.classList.remove('drop-before'); const from = drag; drag = undefined; if (from !== undefined) mutate(pages => move(pages, from, pages.findIndex(v => v.source === p.source))); };
  const item = { root, select, title, badge, canvas, key: '', page: p }; thumbs.set(p.source, item);
  return item;
}
function renderThumbs(pages: readonly Page[]) {
  const present = new Set(pages.map(p => p.source));
  for (const [key, item] of thumbs) if (!present.has(key)) { observer.unobserve(item.root); visibleThumbs.delete(item.root); item.root.remove(); thumbs.delete(key); }
  pages.forEach((p, index) => {
    const item = thumbs.get(p.source) ?? makeThumb(p);
    item.page = p; item.title.textContent = String(index + 1); item.badge.textContent = p.marks.length ? String(p.marks.length) : '';
    item.select.setAttribute('aria-label', '第 ' + (index + 1) + ' 页'); item.select.setAttribute('aria-current', selected === p.source ? 'page' : 'false');
    if (item.key !== String(p.rotation)) {
      item.key = String(p.rotation); observer.unobserve(item.root);
      const canvas = document.createElement('canvas'); item.canvas.replaceWith(canvas); item.canvas = canvas;
      observer.observe(item.root);
    }
    if (side.children[index] !== item.root) side.insertBefore(item.root, side.children[index] ?? null);
  });
}
function emptySide(message: string) { const p = document.createElement('p'); p.className = 'sidebar-empty'; p.textContent = message; side.append(p); }
async function outlineSide(draft: Draft, generation: number) {
  const outline = await draft.source.pdf.getOutline();
  if (generation !== sideGeneration) return;
  if (!outline?.length) { emptySide('此文档没有目录'); return; }
  async function nodes(items: NonNullable<Awaited<ReturnType<PDFDocumentProxy['getOutline']>>>) {
    const list = document.createElement('ul'); list.className = 'outline-list';
    for (const item of items) {
      const li = document.createElement('li'), link = document.createElement('button'); link.type = 'button'; link.textContent = item.title || '未命名章节';
      link.onclick = async () => {
        try { const dest = typeof item.dest === 'string' ? await draft.source.pdf.getDestination(item.dest) : item.dest;
          const ref = dest?.[0]; if (ref == null) return; selectPage((typeof ref === 'number' ? ref : await draft.source.pdf.getPageIndex(ref)) + 1);
        } catch (error) { handle(error); }
      };
      link.disabled = !item.dest; li.append(link); if (item.items.length) li.append(await nodes(item.items)); list.append(li);
    }
    return list;
  }
  const list = await nodes(outline); if (generation === sideGeneration) side.append(list);
}
function marksSide(draft: Draft) {
  const list = document.createElement('ul'); list.className = 'mark-list';
  draft.pages.forEach((p, index) => p.marks.forEach((mark, i) => {
    const li = document.createElement('li');
    li.innerHTML = '<button class="mark-jump" type="button"><b></b><small></small></button>' + ('text' in mark ? button('edit-' + i, 'pencil', '编辑批注') : '') + button('remove-' + i, 'trash-2', '删除批注');
    const jump = li.querySelector<HTMLButtonElement>('.mark-jump')!;
    jump.querySelector('b')!.textContent = 'text' in mark ? mark.text : labels[mark.kind]; jump.querySelector('small')!.textContent = '第 ' + (index + 1) + ' 页 · ' + labels[mark.kind];
    jump.onclick = () => selectPage(p.source);
    li.querySelector<HTMLButtonElement>('[id^="remove-"]')!.onclick = () => mutate(pages => removeMark(pages, p.source, mark.id));
    const edit = li.querySelector<HTMLButtonElement>('[id^="edit-"]');
    if ('text' in mark && edit) edit.onclick = () => openText(mark, p.source, true);
    list.append(li);
  }));
  if (!list.children.length) emptySide('没有未固化的批注'); else side.append(list);
}
function renderSide(reset = false) {
  const draft = doc(); const generation = ++sideGeneration;
  for (const name of ['pages', 'outline', 'marks'] as const) buttonBy('tab-' + name).setAttribute('aria-selected', String(name === tab));
  side.setAttribute('aria-labelledby', 'tab-' + tab); by('page-tools').hidden = tab !== 'pages';
  by('sidebar-title').textContent = { pages: '文档页面', outline: '文档目录', marks: '页面批注' }[tab];
  by('sidebar-count').textContent = draft && tab !== 'outline' ? (tab === 'pages' ? draft.pages.length + ' 页' : draft.pages.reduce((sum, p) => sum + p.marks.length, 0) + ' 条') : '';
  if (reset) { observer.disconnect(); visibleThumbs.clear(); thumbs.clear(); side.replaceChildren(); side.scrollTop = 0; }
  if (!draft) { side.replaceChildren(); emptySide('未打开文档'); return; }
  if (tab === 'pages') renderThumbs(draft.pages);
  else { side.replaceChildren(); if (tab === 'marks') marksSide(draft); else void outlineSide(draft, generation).catch(error => { if (generation === sideGeneration) handle(error); }); }
}
function sync() {
  const draft = doc(); const n = draft?.pages.length ?? 0; const i = onPage();
  for (const node of document.querySelectorAll<HTMLButtonElement>('button[data-doc]')) node.disabled = !draft || busy;
  enabled('sample', !busy); enabled('open', !busy); enabled('empty-open', !busy);
  enabled('undo', !busy && !!history?.canUndo); enabled('redo', !busy && !!history?.canRedo);
  enabled('delete', !busy && n > 1); enabled('prev', !busy && i > 0); enabled('next', !busy && i >= 0 && i < n - 1);
  enabled('move-up', !busy && i > 0); enabled('move-down', !busy && i >= 0 && i < n - 1);
  by('filename').textContent = draft?.source.filename || '未打开文档'; by('filename').title = draft?.source.filename || '';
  by('dirty').hidden = !draft || draft === exported;
  by('page-number').textContent = n ? (i + 1) + ' / ' + n : '—'; by('footer-pages').textContent = n + ' 页';
  by('view-label').textContent = n ? '文档视图' : '阅读区';
  paper.hidden = !draft; by('empty').hidden = !!draft;
}
function draw() {
  const draft = doc(), p = page(); if (!draft || !p) return;
  const width = Math.max(1, scroller.clientWidth - 58), height = Math.max(1, scroller.clientHeight - 52);
  const key = [p.source, p.rotation, zoom, zoom === 'fit' ? width : 0, zoom === 'fit' ? height : 0].join(':');
  overlay.marks = p.marks;
  if (key === paintedKey) { overlay.draw(); return; }
  paintedKey = key; overlay.view = undefined;
  void viewer.show(draft.source.pdf, p, width, height, zoom).then(view => {
    if (!view || doc()?.source !== draft.source) return;
    paper.dataset.readBytes = String(draft.source.stats.bytes);
    paper.dataset.readRequests = String(draft.source.stats.requests);
    paper.dataset.pdfBytes = String(draft.source.blob.size);
    overlay.view = view; overlay.draw();
    by('zoom-value').textContent = Math.round(view.scale * 100) + '%';
    scheduleThumbs();
  }).catch(error => { if (doc()?.source === draft.source && paintedKey === key) { paintedKey = ''; handle(error); } });
}
function refresh() {
  const draft = doc(); if (!draft) { sync(); renderSide(); return; }
  const changed = shown !== draft.source;
  if (changed) { shown = draft.source; paintedKey = ''; }
  if (!page()) selected = draft.pages[0].source;
  sync(); draw(); renderSide(changed);
  if (query.value.trim() && !by('searchbar').hidden) void runSearch(false);
}
function selectPage(source: number) {
  if (busy || !doc()?.pages.some(p => p.source === source) || selected === source) return;
  selected = source; scroller.scrollTop = 0; sync(); draw();
  if (tab === 'pages') renderThumbs(doc()!.pages);
  const thumb = thumbs.get(source)?.root;
  if (thumb) { const a = thumb.getBoundingClientRect(), b = side.getBoundingClientRect(); if (a.top < b.top || a.bottom > b.bottom) thumb.scrollIntoView({ block: 'nearest' }); }
}
function mutate(change: (pages: readonly Page[]) => readonly Page[]) {
  if (preview) return;
  const draft = doc(); if (!draft || busy) return;
  const pages = change(draft.pages); if (pages === draft.pages) return;
  history!.commit({ ...draft, pages }); releaseSources(); refresh(); status('已更新');
}
function openText(mark: Extract<Mark, { text: string }>, source: number, edit = false) {
  if (busy || !page()) return;
  pendingText = { source, mark, edit }; by('text-heading').textContent = labels[mark.kind];
  const field = by<HTMLTextAreaElement>('mark-text'); field.value = mark.text;
  by<HTMLDialogElement>('text-dialog').showModal(); field.focus();
}
const overlay = new Overlay(by<HTMLCanvasElement>('annotation-layer'), mark => mutate(pages => addMark(pages, selected, mark)), mark => openText(mark, selected));
function chooseTool(value: Tool) {
  if (preview && value !== 'select') return;
  tool = value; overlay.tool = value; paper.dataset.tool = tool;
  for (const node of document.querySelectorAll<HTMLButtonElement>('button[data-tool]')) node.setAttribute('aria-pressed', String(node.dataset.tool === value));
}
for (const node of document.querySelectorAll<HTMLButtonElement>('button[data-tool]')) node.onclick = () => chooseTool(node.dataset.tool as Tool);
for (const name of ['pages', 'outline', 'marks'] as const) on('tab-' + name, () => { if (tab !== name) { tab = name; renderSide(true); } });
const narrow = matchMedia('(max-width: 600px)');
function showSidebar(open: boolean) {
  by('sidebar').hidden = !open;
  buttonBy('sidebar-toggle').setAttribute('aria-expanded', String(open));
}
showSidebar(!narrow.matches);
narrow.addEventListener('change', () => showSidebar(!narrow.matches));
on('sidebar-toggle', () => showSidebar(by('sidebar').hidden));
new ResizeObserver(() => { if (zoom === 'fit') draw(); }).observe(scroller);
chooseTool('select'); refresh();

async function start(blob: Blob, filename: string, append = false) {
  const stats = { bytes: 0, requests: 0 };
  const pdf = await openPdf(blob, stats);
  showSource({ pdf, blob, filename, stats }, append);
}
function showSource(source: Source, append = false, reload = false) {
  const { pdf } = source;
  const previousPage = selected;
  paintedKey = '';
  sources.add(source);
  const draft = { source, pages: initialPages(pdf.numPages) };
  if (append && history) history.commit(draft);
  else { history = new History(draft); exported = draft; }
  selected = reload ? Math.min(previousPage, pdf.numPages) : 1; if (!reload) zoom = 'fit'; hits = []; hitIndex = 0; ++searchGeneration; query.value = ''; closeSearch(); chooseTool('select'); refresh(); releaseSources(); status('已载入 ' + pdf.numPages + ' 页');
}
const fileInput = by<HTMLInputElement>('file'), mergeInput = by<HTMLInputElement>('merge-file');
const read = (file: File) => { if (!/\.pdf$/i.test(file.name)) throw new Error('请选择 .pdf 文件'); return file; };
const openFile = (file: File) => { if (!preview) void work('正在打开 PDF…', async () => start(read(file), file.name)); };
on('open', () => fileInput.click()); on('empty-open', () => fileInput.click());
on('sample', () => void work('正在载入示例…', async () => start(await samplePdf(), 'The Paper Trail.pdf')));
fileInput.onchange = () => { const file = fileInput.files?.[0]; fileInput.value = ''; if (file) void openFile(file); };
const stage = document.querySelector('.viewport')!;
stage.addEventListener('dragover', e => { const ev = e as DragEvent; if (ev.dataTransfer?.types.includes('Files')) { ev.preventDefault(); stage.classList.add('drop-target'); } });
stage.addEventListener('dragleave', e => { if (!stage.contains((e as DragEvent).relatedTarget as Node)) stage.classList.remove('drop-target'); });
stage.addEventListener('drop', e => { const ev = e as DragEvent; ev.preventDefault(); stage.classList.remove('drop-target'); const file = ev.dataTransfer?.files[0]; if (file) void openFile(file); });

async function draftOps(draft: Draft) {
  const annotations = (await Promise.all(draft.pages.map((p, index) => appearances(p.marks, index + 1)))).flat();
  return { pageOps: draft.pages.map(p => ({ page: p.source, rotation: p.rotation })), annotations };
}
const progress = (done: number, total: number) => status('正在上传 ' + Math.floor(100 * done / total) + '%…');
function sendDraft(draft: Draft, action: 'export' | 'split' | 'merge', extra: UploadSource[] = [], ranges?: string) {
  return draftOps(draft).then(ops => withUploads([draft.source, ...extra], ([docId, ...extraDocIds]) => {
    status({ export: '正在固化批注…', split: '正在提取页面…', merge: '正在合并 PDF…' }[action]);
    const primary = { docId, ...ops };
    return pdfRequest(action, action === 'merge' ? { primary, extraDocIds } : { ...primary, ranges });
  }, progress));
}
on('export', () => { const draft = doc(); if (draft) void work('正在准备导出…', async () => { download(await sendDraft(draft, 'export'), stem(draft.source.filename) + '-edited.pdf'); exported = draft; status('已导出 PDF'); }); });
on('merge', () => mergeInput.click());
mergeInput.onchange = () => {
  const files = Array.from(mergeInput.files ?? []); mergeInput.value = ''; const draft = doc(); if (!draft || !files.length) return;
  void work('正在准备合并…', async () => {
    const extra = files.map(file => ({ blob: read(file) }));
    try { await start(await sendDraft(draft, 'merge', extra), stem(draft.source.filename) + '-merged.pdf', true); }
    finally { extra.forEach(releaseUpload); }
  });
};
const split = by<HTMLDialogElement>('split-dialog'), ranges = by<HTMLInputElement>('ranges');
on('split', () => { ranges.value = String(onPage() + 1); by('range-error').textContent = ''; split.showModal(); ranges.select(); });
split.querySelector('form')!.onsubmit = event => {
  event.preventDefault(); const draft = doc(); if (!draft) return;
  let selectedPages: string;
  try { selectedPages = parseRanges(ranges.value, draft.pages.length).join(','); }
  catch (error) { by('range-error').textContent = (error as Error).message; return; }
  split.close(); void work('正在提取页面…', async () => {
    const blob = await sendDraft(draft, 'split', [], selectedPages);
    download(blob, stem(draft.source.filename) + '-pages.pdf'); status('已下载提取页');
  });
};
const dialog = by<HTMLDialogElement>('text-dialog');
dialog.querySelector('form')!.onsubmit = event => {
  event.preventDefault(); const current = pendingText; const text = by<HTMLTextAreaElement>('mark-text').value.trim(); if (!current || !text) return;
  dialog.close(); void warmText(text).then(() => {
    const mark = { ...current.mark, text }; mutate(pages => (current.edit ? editMark : addMark)(pages, current.source, mark));
  }).catch(handle);
};
for (const node of document.querySelectorAll<HTMLButtonElement>('[data-close]')) node.onclick = () => by<HTMLDialogElement>(node.dataset.close!).close();
function historyStep(redo: boolean) {
  if (preview || !history || busy || !(redo ? history.canRedo : history.canUndo)) return;
  if (redo) history.redo(); else history.undo(); refresh(); status(redo ? '已重做' : '已撤销');
}
on('undo', () => historyStep(false)); on('redo', () => historyStep(true));
on('rotate', () => mutate(pages => rotate(pages, selected)));
on('delete', () => { const index = onPage(); const old = selected; const draft = doc(); if (!draft || draft.pages.length < 2) return; selected = draft.pages[index + 1]?.source ?? draft.pages[index - 1].source; mutate(pages => remove(pages, old)); });
on('move-up', () => mutate(pages => move(pages, selected, onPage() - 1))); on('move-down', () => mutate(pages => move(pages, selected, onPage() + 1)));
function adjacent(step: number) { const p = doc()?.pages[onPage() + step]; if (p) selectPage(p.source); }
on('prev', () => adjacent(-1)); on('next', () => adjacent(1));
function adjustZoom(step: number) { zoom = Math.min(4, Math.max(.2, Math.round(((viewer.view?.scale ?? 1) + step) * 100) / 100)); draw(); }
on('zoom-out', () => adjustZoom(-.15)); on('zoom-in', () => adjustZoom(.15)); on('zoom-fit', () => { zoom = 'fit'; draw(); });

function showSearch() { if (!doc() || busy) return; by('searchbar').hidden = false; buttonBy('search').setAttribute('aria-expanded', 'true'); query.focus(); query.select(); void runSearch(false); }
function closeSearch() { by('searchbar').hidden = true; buttonBy('search').setAttribute('aria-expanded', 'false'); ++searchGeneration; viewer.setHits([]); }
function displayHits(jump: boolean) {
  const hit = hits[hitIndex]; if (jump && hit) selectPage(hit.source);
  viewer.setHits(hits, hit); by('search-results').textContent = !query.value.trim() ? '' : (hits.length ? (hitIndex + 1) + ' / ' + hits.length : '无匹配');
  enabled('match-prev', hits.length > 0); enabled('match-next', hits.length > 0);
}
async function runSearch(jump: boolean) {
  const draft = doc(); if (!draft) return; const gen = ++searchGeneration;
  try {
    const old = hits[hitIndex]; const result = await searchPdf(draft.source.pdf, draft.pages, query.value.trim(), () => gen === searchGeneration);
    if (gen !== searchGeneration) return;
    hits = result; hitIndex = jump || !old ? 0 : Math.max(0, hits.findIndex(h => h.source === old.source && h.start === old.start)); displayHits(jump);
  } catch (error) { if (gen === searchGeneration) handle(error); }
}
function shiftHit(step: number) { if (hits.length) { hitIndex = (hitIndex + step + hits.length) % hits.length; displayHits(true); } }
on('search', () => by('searchbar').hidden ? showSearch() : closeSearch()); on('search-close', closeSearch); on('match-prev', () => shiftHit(-1)); on('match-next', () => shiftHit(1));
query.oninput = () => void runSearch(true); query.onkeydown = event => { if (event.key === 'Enter') { event.preventDefault(); shiftHit(event.shiftKey ? -1 : 1); } if (event.key === 'Escape') { closeSearch(); buttonBy('search').focus(); } };
window.addEventListener('keydown', event => {
  if (document.querySelector('dialog[open]')) return;
  const key = event.key.toLowerCase(); const cmd = event.ctrlKey || event.metaKey;
  if (cmd && key === 'f' && doc()) { event.preventDefault(); showSearch(); return; }
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement || !doc()) return;
  if (preview && cmd && ['s', 'z', 'y'].includes(key)) { event.preventDefault(); return; }
  if (cmd && (key === 's' || key === 'z' || key === 'y')) { event.preventDefault(); key === 's' ? buttonBy('export').click() : historyStep(key === 'y' || event.shiftKey); }
  else if (!cmd && ['+', '=', '-', '0'].includes(key)) { event.preventDefault(); key === '0' ? buttonBy('zoom-fit').click() : adjustZoom(key === '-' ? -.15 : .15); }
});

if (preview) {
  for (const selector of ['#open','#empty-open','#sample','#export','#undo','#redo','.draw-tools','#rotate','#delete','#merge','#split','#tab-marks','#page-tools']) {
    document.querySelector(selector)?.setAttribute('style', 'display:none');
  }
  by('empty').querySelector('h1')!.textContent = 'PDF 预览';
}
connectStudio({ kind: 'pdf', theme: setTheme, error: handle, async load(url, name, signal, reload) {
  status('正在打开 PDF…');
  const stats = { bytes: 0, requests: 0 };
  const blob = preview ? new Blob() : await fetchStudioFile(url, name, signal);
  const pdf = await (preview ? openPdfUrl(url.href, signal) : openPdf(blob, stats));
  if (signal.aborted) { await pdf.destroy(); return; }
  showSource({ pdf, blob, filename: name, stats }, false, reload);
  return { pages: pdf.numPages };
} });
