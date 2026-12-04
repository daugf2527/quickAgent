export type Point = readonly [number, number];
export type Tool = 'select' | 'highlight' | 'box' | 'arrow' | 'pen' | 'text' | 'note';
export type Mark = { id: string } & (
  | { kind: 'highlight' | 'box' | 'arrow'; from: Point; to: Point }
  | { kind: 'pen'; points: readonly Point[] }
  | { kind: 'text' | 'note'; text: string; at: Point; right: Point; up: Point }
);
export interface Page { readonly source: number; readonly rotation: number; readonly marks: readonly Mark[] }
export const initialPages = (count: number): readonly Page[] => Array.from({ length: count }, (_, i) => ({ source: i + 1, rotation: 0, marks: [] }));
function update(pages: readonly Page[], source: number, change: (page: Page) => Page) {
  return pages.some(page => page.source === source) ? pages.map(page => page.source === source ? change(page) : page) : pages;
}
export const rotate = (pages: readonly Page[], source: number, angle = 90) => update(pages, source, page => ({ ...page, rotation: (page.rotation + angle % 360 + 360) % 360 }));
export const remove = (pages: readonly Page[], source: number) => pages.length <= 1 || !pages.some(page => page.source === source) ? pages : pages.filter(page => page.source !== source);
export function move(pages: readonly Page[], source: number, to: number) {
  const from = pages.findIndex(page => page.source === source);
  if (from < 0 || to < 0 || to >= pages.length || from === to) return pages;
  const next = [...pages]; next.splice(to, 0, next.splice(from, 1)[0]); return next;
}
export const addMark = (pages: readonly Page[], source: number, mark: Mark) => update(pages, source, page => ({ ...page, marks: [...page.marks, mark] }));
export const editMark = (pages: readonly Page[], source: number, mark: Mark) => update(pages, source, page => ({ ...page, marks: page.marks.map(old => old.id === mark.id ? mark : old) }));
export const removeMark = (pages: readonly Page[], source: number, id: string) => update(pages, source, page => ({ ...page, marks: page.marks.filter(mark => mark.id !== id) }));
export class History<T> {
  private past: T[] = [];
  private future: T[] = [];
  constructor(private value: T, private limit = 100) {}
  values(): readonly T[] { return [...this.past, this.value, ...this.future]; }
  get current() { return this.value; }
  get canUndo() { return this.past.length > 0; }
  get canRedo() { return this.future.length > 0; }
  commit(value: T) { if (value === this.value) return false; this.past.push(this.value); if (this.past.length > this.limit) this.past.shift(); this.value = value; this.future = []; return true; }
  undo() { if (this.canUndo) { this.future.push(this.value); this.value = this.past.pop()!; } return this.value; }
  redo() { if (this.canRedo) { this.past.push(this.value); this.value = this.future.pop()!; } return this.value; }
}
export function parseRanges(input: string, count: number) {
  const result: number[] = []; const seen = new Set<number>();
  for (const item of input.split(',')) {
    const match = /^\s*(\d+)\s*(?:-\s*(\d+)\s*)?$/.exec(item);
    if (!match) throw new Error('请输入有效的页码范围，例如 1-3,5。');
    const start = Number(match[1]), end = Number(match[2] ?? match[1]);
    if (start < 1 || end < start || end > count) throw new Error('页码超出范围。');
    for (let page = start; page <= end; page++) { if (seen.has(page)) throw new Error('页码不能重复。'); seen.add(page); result.push(page); }
  }
  return result;
}

