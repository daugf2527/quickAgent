import type { DocumentAdapter, Match, SearchOptions } from './adapter'
import { DecorationStore } from './decorations'
export class SearchController<Doc, Op, Selection = unknown, OutlineItem = unknown> {
  constructor(readonly adapter: DocumentAdapter<Doc, Op, Selection, OutlineItem>, readonly decorations: DecorationStore) {}
  find(doc: Doc, query: string, options?: SearchOptions) {
    const matches = query ? this.adapter.findMatches?.(doc, query, options) ?? [] : []
    this.decorations.replace('search', matches.map((m, i) => ({ ...m, key: 'search:' + i, kind: 'search' })))
    return matches
  }
  replace(matches: readonly Match[], text: string, toOps: (matches: readonly Match[], text: string) => readonly Op[]) {
    return toOps(matches, text)
  }
}
