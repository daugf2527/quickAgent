export interface Anchor { id: string; offset: number }
export interface SelectionRange { anchor: Anchor; focus: Anchor }
export interface Match { id: string; start: number; end: number }
export interface SearchOptions { caseSensitive?: boolean }
export interface TransactionResult<Doc, Op> { doc: Doc; inverseOps: Op[] }
export interface DocumentAdapter<Doc, Op, Selection = unknown, OutlineItem = unknown> {
  readonly kind: string
  // Must not mutate the input, including when an operation fails.
  apply(doc: Doc, ops: readonly Op[]): TransactionResult<Doc, Op>
  mapSelection?(selection: Selection, ops: readonly Op[]): Selection | undefined
  extractOutline?(doc: Doc): OutlineItem[]
  stats?(doc: Doc): Record<string, number | string>
  findMatches?(doc: Doc, query: string, options?: SearchOptions): Match[]
}
