export type Align = 'left' | 'center' | 'right' | 'justify'
export interface TextRun {
  text: string; bold?: boolean; italic?: boolean; underline?: boolean; strike?: boolean
  color?: string; fontSizePt?: number; fontFamily?: string
}
export interface ParagraphBlock { id: string; type: 'paragraph'; align: Align; runs: TextRun[] }
export interface HeadingBlock { id: string; type: 'heading'; level: 1 | 2 | 3; align: Align; runs: TextRun[] }
export interface ListBlock { id: string; type: 'list_item'; ordered: boolean; level: number; runs: TextRun[] }
export interface Cell { id: string; blocks: ParagraphBlock[] }
export interface Row { id: string; cells: Cell[] }
export interface TableBlock { id: string; type: 'table'; rows: Row[] }
export interface ImageBlock { id: string; type: 'image'; mediaId: string; widthPx: number; heightPx: number; alt: string }
export interface PageBreakBlock { id: string; type: 'page_break' }
export type TextBlock = ParagraphBlock | HeadingBlock | ListBlock
export type Block = TextBlock | TableBlock | ImageBlock | PageBreakBlock
export interface Media { mime: string; dataBase64: string }
export interface Page { widthMm: number; heightMm: number; marginsMm: { top: number; right: number; bottom: number; left: number } }
export interface DocxDocument {
  version: 1; title: string; page: Page; blocks: Block[]; media: Record<string, Media>; preservedPackageBase64?: string
}
export function id(): string {
  if (typeof crypto.randomUUID === 'function') return 'b_' + crypto.randomUUID()
  // LAN HTTP previews also create a paragraph before opening the document.
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  return 'b_' + Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
}
export const paragraph = (text = '', key = id()): ParagraphBlock => ({ id: key, type: 'paragraph', align: 'left', runs: text ? [{ text }] : [] })
export const blank = (): DocxDocument => ({ version: 1, title: '未命名文档', page: { widthMm: 210, heightMm: 297,
  marginsMm: { top: 25.4, right: 25.4, bottom: 25.4, left: 25.4 } }, blocks: [], media: {} })
export const isText = (b: Block): b is TextBlock => 'runs' in b
export const textOf = (runs: readonly TextRun[]) => runs.map(run => run.text).join('')
export function* textBlocks(doc: DocxDocument): Iterable<TextBlock> {
  for (const b of doc.blocks) {
    if (isText(b)) yield b
    if (b.type === 'table') for (const r of b.rows) for (const c of r.cells) yield* c.blocks
  }
}
export function makeCell(): Cell { return { id: id(), blocks: [paragraph()] } }
export function makeRow(columns: number): Row { return { id: id(), cells: Array.from({ length: columns }, makeCell) } }

