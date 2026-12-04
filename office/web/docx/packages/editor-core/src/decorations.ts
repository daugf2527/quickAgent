import type { Match } from './adapter'
export interface Decoration extends Match { key: string; kind: string; label?: string }
export class DecorationStore {
  #items = new Map<string, Decoration>()
  #listeners = new Set<() => void>()
  subscribe(fn: () => void) { this.#listeners.add(fn); return () => { this.#listeners.delete(fn) } }
  #emit() { this.#listeners.forEach(fn => fn()) }
  set(item: Decoration) { this.#items.set(item.key, { ...item }); this.#emit() }
  delete(key: string) { if (this.#items.delete(key)) this.#emit() }
  replace(kind: string, items: readonly Decoration[]) {
    for (const [key, value] of this.#items) if (value.kind === kind) this.#items.delete(key)
    for (const item of items) this.#items.set(item.key, { ...item, kind })
    this.#emit()
  }
  list(id?: string) { return [...this.#items.values()].filter(item => id === undefined || item.id === id).map(item => ({ ...item })) }
}
