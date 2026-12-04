export interface HistoryEntry<Op, Selection = unknown> {
  forward: readonly Op[]; inverse: readonly Op[]; before: number; after: number; time: number; key?: string
  selectionBefore?: Selection; selectionAfter?: Selection
}
export class HistoryStack<Op, Selection = unknown> {
  readonly past: HistoryEntry<Op, Selection>[] = []
  readonly future: HistoryEntry<Op, Selection>[] = []
  constructor(readonly coalesceWindowMs = 650) {}
  push(entry: HistoryEntry<Op, Selection>, boundary: number) {
    const prev = this.past.at(-1)
    if (!this.future.length && prev && entry.key && prev.key === entry.key && prev.after === entry.before &&
        prev.after !== boundary && entry.time >= prev.time && entry.time - prev.time <= this.coalesceWindowMs) {
      this.past[this.past.length - 1] = { ...entry, before: prev.before, selectionBefore: prev.selectionBefore,
        forward: [...prev.forward, ...entry.forward], inverse: [...entry.inverse, ...prev.inverse] }
    } else this.past.push(entry)
    this.future.length = 0
  }
}
