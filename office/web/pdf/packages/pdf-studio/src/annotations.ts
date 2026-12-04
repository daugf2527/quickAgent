import { toPdf, toView, type Viewport } from './pdf-viewer';
import type { Mark, Point, Tool } from './state';
import '@fontsource/noto-sans-sc/400.css';

const font = '16px "Noto Sans SC", sans-serif';
const ink = '#176954';
export const labels: Record<Tool, string> = { select: '选择', highlight: '荧光笔', box: '方框', arrow: '箭头', pen: '画笔', text: '文字批注', note: '便签' };
const sub = (a: Point, b: Point): Point => [a[0] - b[0], a[1] - b[1]];
const at = (p: Point, x: Point, y: Point, w: number, h: number): Point => [p[0] + x[0] * w + y[0] * h, p[1] + x[1] * w + y[1] * h];
const rect = (a: Point, b: Point): [number, number, number, number] => [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1])];

type TextMark = Extract<Mark, { text: string }>;
function layout(ctx: CanvasRenderingContext2D, mark: TextMark) {
  ctx.font = font;
  const lines = mark.text.split('\n').flatMap(line => {
    const wrapped: string[] = []; let row = '';
    for (const char of line) {
      if (row && ctx.measureText(row + char).width > 255) { wrapped.push(row); row = ''; }
      row += char;
    }
    return [...wrapped, row];
  });
  return { lines, width: Math.ceil(Math.max(16, ...lines.map(line => ctx.measureText(line).width))) + 18, height: lines.length * 24 + 10 };
}
function drawText(ctx: CanvasRenderingContext2D, mark: TextMark, size = layout(ctx, mark)) {
  ctx.font = font; ctx.textBaseline = 'top';
  if (mark.kind === 'note') { ctx.fillStyle = '#fff2b9'; ctx.fillRect(0, 0, size.width, size.height); }
  ctx.fillStyle = mark.kind === 'note' ? '#65461e' : ink;
  size.lines.forEach((line, i) => ctx.fillText(line, 9, 5 + i * 24));
  return size;
}
export async function warmText(text: string) { await document.fonts.load(font, text); }
export async function appearances(marks: readonly Mark[], page: number) {
  const result: Record<string, unknown>[] = [];
  for (const mark of marks) {
    if ('text' in mark) {
      await warmText(mark.text);
      const canvas = document.createElement('canvas'); const ctx = canvas.getContext('2d')!;
      const size = layout(ctx, mark);
      canvas.width = size.width * 2; canvas.height = size.height * 2;
      ctx.scale(2, 2); drawText(ctx, mark, size);
      const [x, y] = at(mark.at, mark.right, mark.up, 0, -size.height);
      result.push({ page, kind: 'png', pngBase64: canvas.toDataURL('image/png').split(',')[1], matrix: [mark.right[0] * size.width, mark.right[1] * size.width, mark.up[0] * size.height, mark.up[1] * size.height, x, y] });
    } else if (mark.kind === 'pen') result.push({ page, kind: mark.kind, points: mark.points });
    else if (mark.kind === 'arrow') result.push({ page, kind: mark.kind, from: mark.from, to: mark.to });
    else result.push({ page, kind: mark.kind, rect: rect(mark.from, mark.to) });
  }
  return result;
}

function paint(ctx: CanvasRenderingContext2D, view: Viewport, mark: Mark) {
  ctx.save();
  ctx.strokeStyle = ink; ctx.lineWidth = Math.max(1, 2.4 * view.scale); ctx.lineCap = 'round'; ctx.lineJoin = 'round';
  if ('text' in mark) {
    const p = toView(view, mark.at);
    const xp = sub(toView(view, at(mark.at, mark.right, mark.up, 1, 0)), p);
    const yp = sub(toView(view, at(mark.at, mark.right, mark.up, 0, -1)), p);
    ctx.transform(xp[0], xp[1], yp[0], yp[1], p[0], p[1]); drawText(ctx, mark);
  } else if (mark.kind === 'pen') {
    ctx.beginPath(); mark.points.forEach((p, i) => i ? ctx.lineTo(...toView(view, p)) : ctx.moveTo(...toView(view, p))); ctx.stroke();
  } else if (mark.kind === 'arrow') {
    const a = toView(view, mark.from), b = toView(view, mark.to);
    const d = Math.atan2(b[1] - a[1], b[0] - a[0]);
    ctx.beginPath(); ctx.moveTo(...a); ctx.lineTo(...b);
    for (const angle of [d - .5, d + .5]) { ctx.moveTo(...b); ctx.lineTo(b[0] - 11 * view.scale * Math.cos(angle), b[1] - 11 * view.scale * Math.sin(angle)); }
    ctx.stroke();
  } else {
    const bounds = rect(toView(view, mark.from), toView(view, mark.to));
    if (mark.kind === 'highlight') { ctx.fillStyle = 'rgba(255,201,38,.36)'; ctx.fillRect(...bounds); }
    else ctx.strokeRect(...bounds);
  }
  ctx.restore();
}

export class Overlay {
  view?: Viewport;
  marks: readonly Mark[] = [];
  tool: Tool = 'select';
  private active?: { pointer: number; start: Point; points: Point[]; draft?: Mark };
  constructor(readonly canvas: HTMLCanvasElement, onMark: (mark: Mark) => void, onText: (mark: TextMark) => void) {
    const point = (event: PointerEvent) => {
      const r = canvas.getBoundingClientRect();
      return toPdf(this.view!, Math.max(0, Math.min(r.width, event.clientX - r.x)), Math.max(0, Math.min(r.height, event.clientY - r.y)));
    };
    canvas.addEventListener('pointerdown', event => {
      const view = this.view;
      if (!view || this.tool === 'select' || event.button !== 0) return;
      event.preventDefault(); const start = point(event);
      if (this.tool === 'text' || this.tool === 'note') {
        const [x, y] = toView(view, start);
        onText({ kind: this.tool, id: crypto.randomUUID(), text: '', at: start, right: sub(toPdf(view, x + view.scale, y), start), up: sub(toPdf(view, x, y - view.scale), start) });
      } else { canvas.setPointerCapture(event.pointerId); this.active = { pointer: event.pointerId, start, points: [start] }; }
    });
    const draft = (event: PointerEvent) => {
      const a = this.active; if (!a || a.pointer !== event.pointerId || !this.view) return;
      const p = point(event);
      if (this.tool === 'pen') { if (a.points.length < 20000) a.points.push(p); a.draft = { kind: 'pen', id: '', points: a.points }; }
      else if (this.tool === 'arrow' || this.tool === 'box' || this.tool === 'highlight') a.draft = { kind: this.tool, id: '', from: a.start, to: p };
    };
    canvas.addEventListener('pointermove', event => { draft(event); if (this.active) this.draw(); });
    canvas.addEventListener('pointerup', event => {
      draft(event); const active = this.active; this.active = undefined; this.draw();
      if (!active?.draft || !this.view) return;
      const from = toView(this.view, active.start), to = toView(this.view, point(event));
      if (active.draft.kind === 'pen' ? active.points.some(p => Math.hypot(...sub(toView(this.view!, p), from)) >= 3) : Math.hypot(...sub(to, from)) >= 3) {
        const mark = active.draft;
        if ((mark.kind === 'box' || mark.kind === 'highlight') && (Math.abs(from[0] - to[0]) < 2 || Math.abs(from[1] - to[1]) < 2)) return;
        onMark({ ...mark, id: crypto.randomUUID() });
      }
    });
    canvas.addEventListener('pointercancel', () => { this.active = undefined; this.draw(); });
  }
  draw() {
    const view = this.view;
    if (!view) return;
    const ctx = this.canvas.getContext('2d')!;
    const density = Math.min(2, window.devicePixelRatio || 1, Math.sqrt(12_000_000 / (view.width * view.height)));
    const width = Math.ceil(view.width * density), height = Math.ceil(view.height * density);
    if (this.canvas.width !== width || this.canvas.height !== height) { this.canvas.width = width; this.canvas.height = height; }
    ctx.setTransform(density, 0, 0, density, 0, 0); ctx.clearRect(0, 0, view.width, view.height);
    for (const mark of this.marks) paint(ctx, view, mark);
    if (this.active?.draft) paint(ctx, view, this.active.draft);
  }
}

