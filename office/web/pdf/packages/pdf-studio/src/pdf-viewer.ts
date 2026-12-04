import { getDocument, GlobalWorkerOptions, PDFDataRangeTransport, TextLayer, type PDFDocumentProxy, type PDFPageProxy, type RenderTask } from 'pdfjs-dist';
import worker from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
import type { Page, Point } from './state';
GlobalWorkerOptions.workerSrc = worker;
const assets = new URL('./pdfjs/', document.baseURI);
const CHUNK = 256 * 1024;
const SMALL_PDF = 8 * 1024 * 1024;
export interface ReadStats { bytes: number; requests: number }

class BlobRangeTransport extends PDFDataRangeTransport {
  private aborted = false;
  constructor(private blob: Blob, private stats: ReadStats, private fail: (error: unknown) => void) {
    super(blob.size, null);
  }
  override requestDataRange(begin: number, end: number) {
    if (this.aborted) return;
    void this.blob.slice(begin, end).arrayBuffer().then(buffer => {
      if (this.aborted) return;
      this.stats.bytes += buffer.byteLength;
      this.stats.requests++;
      this.onDataRange(begin, new Uint8Array(buffer));
    }).catch(error => { if (!this.aborted) this.fail(error); });
  }
  override abort() { this.aborted = true; }
}

export async function openPdf(blob: Blob, stats: ReadStats) {
  let fail!: (reason: unknown) => void;
  const failed = new Promise<never>((_, reject) => { fail = reject; });
  const input = blob.size < SMALL_PDF
    ? { data: new Uint8Array(await blob.arrayBuffer()) }
    : { range: new BlobRangeTransport(blob, stats, error => { fail(error); void task.destroy().catch(() => {}); }), rangeChunkSize: CHUNK, disableAutoFetch: true, disableStream: true };
  if ('data' in input) { stats.bytes = blob.size; stats.requests = 1; }
  const task = getDocument({ ...input, cMapUrl: new URL('cmaps/', assets).href, cMapPacked: true, standardFontDataUrl: new URL('standard_fonts/', assets).href, wasmUrl: new URL('wasm/', assets).href, isEvalSupported: false });
  try { return await Promise.race([task.promise, failed]); }
  catch (error) { await task.destroy().catch(() => {}); throw error; }
}
export async function openPdfUrl(url: string, signal: AbortSignal) {
  signal.throwIfAborted();
  const task = getDocument({ url, rangeChunkSize: CHUNK, disableAutoFetch: true, disableStream: true,
    cMapUrl: new URL('cmaps/', assets).href, cMapPacked: true, standardFontDataUrl: new URL('standard_fonts/', assets).href,
    wasmUrl: new URL('wasm/', assets).href, isEvalSupported: false });
  const abort = () => { void task.destroy().catch(() => {}); };
  signal.addEventListener('abort', abort, { once: true });
  try { return await task.promise; }
  catch (error) { await task.destroy().catch(() => {}); throw error; }
  finally { signal.removeEventListener('abort', abort); }
}
export type Viewport = ReturnType<PDFPageProxy['getViewport']>;
export const toPdf = (view: Viewport, x: number, y: number): Point => view.convertToPdfPoint(x, y) as [number, number];
export const toView = (view: Viewport, [x, y]: Point): Point => view.convertToViewportPoint(x, y) as [number, number];
const angle = (page: PDFPageProxy, rotation: number) => (page.rotate + rotation) % 360;
export async function paintThumb(pdf: PDFDocumentProxy, page: Page, canvas: HTMLCanvasElement) {
  const p = await pdf.getPage(page.source);
  const natural = p.getViewport({ scale: 1, rotation: angle(p, page.rotation) });
  const viewport = natural.clone({ scale: Math.min(90 / natural.width, 106 / natural.height) });
  canvas.width = Math.ceil(viewport.width * 2); canvas.height = Math.ceil(viewport.height * 2);
  canvas.style.width = viewport.width + 'px'; canvas.style.height = viewport.height + 'px';
  await p.render({ canvas, viewport, transform: [2, 0, 0, 2, 0, 0] }).promise;
  canvas.dataset.ready = 'true';
}
interface Segment { start: number; end: number }
export interface Hit { source: number; start: number; end: number }
interface Indexed { text: string; segments: Segment[] }
const cache = new WeakMap<PDFDocumentProxy, Map<number, Promise<Indexed>>>();
function indexPage(pdf: PDFDocumentProxy, source: number) {
  let pages = cache.get(pdf);
  if (!pages) { pages = new Map(); cache.set(pdf, pages); }
  let promise = pages.get(source);
  if (!promise) {
    promise = pdf.getPage(source).then(p => p.getTextContent()).then(({ items }) => {
      let text = ''; const segments: Segment[] = [];
      for (const item of items) {
        if (!('str' in item)) continue;
        segments.push({ start: text.length, end: text.length + item.str.length });
        text += item.str + (item.hasEOL ? ' ' : '');
      }
      return { text, segments };
    });
    pages.set(source, promise);
  }
  return promise;
}
export async function searchPdf(pdf: PDFDocumentProxy, pages: readonly Page[], query: string, alive: () => boolean): Promise<Hit[]> {
  const hits: Hit[] = [];
  if (!query) return hits;
  const expression = new RegExp(Array.from(query, c => /[\\^$.*+?()[\]{}|]/.test(c) ? '\\' + c : c).join(''), 'giu');
  for (const { source } of pages) {
    if (!alive()) return [];
    const { text } = await indexPage(pdf, source);
    for (const match of text.matchAll(expression)) hits.push({ source, start: match.index, end: match.index + match[0].length });
  }
  return hits;
}

export class Viewer {
  private task?: RenderTask;
  private layer?: TextLayer;
  private version = 0;
  private indexed?: Indexed;
  private divs: HTMLElement[] = [];
  private hits: readonly Hit[] = [];
  private focus?: Hit;
  view?: Viewport;
  source = 0;
  constructor(readonly paper: HTMLElement, readonly canvas: HTMLCanvasElement, readonly text: HTMLElement, readonly matches: HTMLElement) {}
  async show(pdf: PDFDocumentProxy, page: Page, width: number, height: number, zoom: number | 'fit') {
    const job = ++this.version;
    this.task?.cancel(); this.layer?.cancel(); this.paper.dataset.ready = 'false'; this.view = undefined;
    this.indexed = undefined; this.divs = []; this.matches.replaceChildren(); this.text.replaceChildren();
    const p = await pdf.getPage(page.source);
    if (job !== this.version) return;
    const natural = p.getViewport({ scale: 1, rotation: angle(p, page.rotation) });
    const fit = Math.max(0.15, Math.min(width / natural.width, height / natural.height, 1.45));
    const view = natural.clone({ scale: zoom === 'fit' ? fit : zoom });
    const ratio = Math.min(window.devicePixelRatio || 1, 2.5, Math.sqrt(24_000_000 / (view.width * view.height)));
    this.paper.style.width = view.width + 'px'; this.paper.style.height = view.height + 'px';
    this.paper.style.setProperty('--scale-factor', String(view.scale));
    this.paper.style.setProperty('--user-unit', String(p.userUnit));
    this.paper.style.setProperty('--total-scale-factor', 'calc(var(--scale-factor) * var(--user-unit))');
    this.canvas.width = Math.ceil(view.width * ratio); this.canvas.height = Math.ceil(view.height * ratio);
    this.task = p.render({ canvas: this.canvas, viewport: view, transform: [ratio, 0, 0, ratio, 0, 0] });
    this.layer = new TextLayer({ container: this.text, textContentSource: p.streamTextContent(), viewport: view });
    try { await Promise.all([this.task.promise, this.layer.render()]); }
    catch (error) { if (job !== this.version) return; throw error; }
    if (job !== this.version) return;
    const indexed = await indexPage(pdf, page.source);
    if (job !== this.version) return;
    this.view = view; this.source = page.source; this.indexed = indexed; this.divs = this.layer.textDivs;
    this.paper.dataset.ready = 'true'; this.paper.dataset.rotation = String(view.rotation);
    this.setHits(this.hits, this.focus);
    return view;
  }
  setHits(hits: readonly Hit[], current?: Hit) {
    this.hits = hits; this.focus = current; this.matches.replaceChildren();
    if (!this.indexed) return;
    const paper = this.paper.getBoundingClientRect();
    for (const hit of hits) {
      if (hit.source !== this.source) continue;
      this.indexed.segments.forEach(({ start, end }, i) => {
        if (start >= hit.end || end <= hit.start) return;
        const node = this.divs[i]?.firstChild;
        if (node?.nodeType !== Node.TEXT_NODE) return;
        const range = new Range();
        const length = node.textContent!.length;
        range.setStart(node, Math.min(length, Math.max(0, hit.start - start)));
        range.setEnd(node, Math.min(length, hit.end - start));
        for (const rect of range.getClientRects()) {
          const mark = document.createElement('i'); mark.className = hit === current ? 'match current' : 'match';
          Object.assign(mark.style, { left: rect.left - paper.left + 'px', top: rect.top - paper.top + 'px', width: rect.width + 'px', height: rect.height + 'px' });
          this.matches.append(mark);
        }
      });
    }
  }
}

