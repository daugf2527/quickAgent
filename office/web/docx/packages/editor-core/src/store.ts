import type { DocumentAdapter } from './adapter'
import { HistoryStack } from './history'
export interface Transaction<Op, Selection = unknown> { ops: readonly Op[]; expectedRevision?: number; coalesceKey?: string; time?: number; selectionBefore?: Selection; selectionAfter?: Selection }
export class EditorStore<Doc, Op, Selection = unknown, OutlineItem = unknown> {
  #doc: Doc
  #revision = 0
  #state = 0
  #saved = 0
  #listeners = new Set<() => void>()
  #history: HistoryStack<Op, Selection>
  #selection?: Selection
  constructor(readonly adapter: DocumentAdapter<Doc, Op, Selection, OutlineItem>, doc: Doc, coalesceWindowMs?: number) {
    this.#doc = doc
    this.#history = new HistoryStack(coalesceWindowMs)
  }
  get selection() { return this.#selection }
  setSelection(selection: Selection) { this.#selection = selection }
  get doc() { return this.#doc }
  get revision() { return this.#revision }
  get checkpoint() { return this.#state }
  get dirty() { return this.#state !== this.#saved }
  get canUndo() { return this.#history.past.length > 0 }
  get canRedo() { return this.#history.future.length > 0 }
  subscribe(fn: () => void) { this.#listeners.add(fn); return () => { this.#listeners.delete(fn) } }
  #emit() { for (const fn of this.#listeners) fn() }
  markSaved(checkpoint = this.#state) { this.#saved = checkpoint; this.#emit() }
  dispatch(tx: Transaction<Op, Selection>) {
    if (tx.expectedRevision !== undefined && tx.expectedRevision !== this.#revision) throw new Error('Revision conflict')
    if (!tx.ops.length) return
    const { doc, inverseOps } = this.adapter.apply(this.#doc, tx.ops)
    if (doc === this.#doc) return
    const selectionBefore = tx.selectionBefore ?? this.#selection
    const selectionAfter = tx.selectionAfter ?? (selectionBefore === undefined ? undefined :
      this.adapter.mapSelection ? this.adapter.mapSelection(selectionBefore, tx.ops) : selectionBefore)
    const next = ++this.#revision
    this.#history.push({ forward: [...tx.ops], inverse: inverseOps, before: this.#state, after: next,
      time: tx.time ?? Date.now(), key: tx.coalesceKey, selectionBefore, selectionAfter }, this.#saved)
    this.#selection = selectionAfter
    this.#doc = doc; this.#state = next; this.#emit()
  }
  undo() { return this.#move(true) }
  redo() { return this.#move(false) }
  #move(back: boolean) {
    const { past, future } = this.#history
    const [from, to] = back ? [past, future] : [future, past]
    const entry = from.at(-1)
    if (!entry) return false
    const { doc } = this.adapter.apply(this.#doc, back ? entry.inverse : entry.forward)
    from.pop(); to.push(entry)
    this.#selection = back ? entry.selectionBefore : entry.selectionAfter
    this.#doc = doc; this.#state = back ? entry.before : entry.after; this.#revision++; this.#emit()
    return true
  }
}
