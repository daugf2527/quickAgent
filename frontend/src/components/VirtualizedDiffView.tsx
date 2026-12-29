import { useEffect, useMemo, useRef, useState } from 'react'
import clsx from 'clsx'
import type { HighlightSpan } from '../dsh/ui-primitives/code-highlighting.ts'
import type { InlineDiffResult } from '../filePreviewDiff.ts'
import css from './FilePreviewPane.module.css'

const ROW_HEIGHT = 20
const OVERSCAN = 28

export function renderCodeSpans(spans: readonly HighlightSpan[] | undefined, fallback: string) {
  if (!spans || spans.length === 0) return fallback || ' '
  return spans.map((span, idx) => <span key={idx} style={span.style}>{span.text}</span>)
}

export function VirtualizedDiffView({
  diffResult,
  highlightLine,
  hunkCursor,
  autoScrollKey,
  newHighlighted,
  oldHighlighted,
  truncatedNotice,
}: {
  readonly diffResult: InlineDiffResult
  readonly highlightLine?: number | undefined
  readonly hunkCursor: { index: number; seq: number }
  readonly autoScrollKey: string
  readonly newHighlighted?: readonly (readonly HighlightSpan[])[] | undefined
  readonly oldHighlighted?: readonly (readonly HighlightSpan[])[] | undefined
  readonly truncatedNotice?: string | undefined
}) {
  const scrollerRef = useRef<HTMLDivElement | null>(null)
  const didAutoScrollRef = useRef('')
  const rafRef = useRef(0)
  const [viewport, setViewport] = useState({ scrollTop: 0, height: 600 })

  const totalRows = diffResult.rows.length
  const totalHeight = totalRows * ROW_HEIGHT

  // Measure viewport height dynamically with ResizeObserver.
  useEffect(() => {
    const el = scrollerRef.current
    if (!el) return
    const sync = () => {
      setViewport(prev => (prev.height === el.clientHeight ? prev : { ...prev, height: el.clientHeight || 600 }))
    }
    sync()
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(sync) : null
    observer?.observe(el)
    return () => {
      observer?.disconnect()
      if (rafRef.current) cancelAnimationFrame(rafRef.current)
    }
  }, [])

  const scrollToRow = (rowIndex: number) => {
    const el = scrollerRef.current
    if (!el) return
    const targetTop = Math.max(0, rowIndex * ROW_HEIGHT - Math.floor((el.clientHeight || 500) / 2))
    el.scrollTop = targetTop
    setViewport(prev => ({ ...prev, scrollTop: targetTop }))
  }

  // Scroll to requested `:line` or first changed hunk.
  useEffect(() => {
    if (highlightLine !== undefined) {
      const idx = diffResult.rows.findIndex(r => r.newLine === highlightLine)
      if (idx >= 0) {
        scrollToRow(idx)
        return
      }
    }
    if (diffResult.hunkIndices.length > 0 && didAutoScrollRef.current !== autoScrollKey) {
      didAutoScrollRef.current = autoScrollKey
      const firstIdx = diffResult.hunkIndices[0]
      if (firstIdx !== undefined) scrollToRow(firstIdx)
    }
  }, [autoScrollKey, diffResult, highlightLine])

  // Explicit hunk navigation via ↑ / ↓ toolbar buttons.
  useEffect(() => {
    if (hunkCursor.seq === 0 || diffResult.hunkIndices.length === 0) return
    const targetRow = diffResult.hunkIndices[hunkCursor.index % diffResult.hunkIndices.length]
    if (targetRow !== undefined) scrollToRow(targetRow)
  }, [diffResult, hunkCursor])

  const { startIdx, endIdx } = useMemo(() => {
    const rawStart = Math.floor(viewport.scrollTop / ROW_HEIGHT) - OVERSCAN
    const rawEnd = Math.ceil((viewport.scrollTop + viewport.height) / ROW_HEIGHT) + OVERSCAN
    const start = Math.max(0, rawStart)
    const end = Math.min(totalRows, Math.max(start, rawEnd))
    return { startIdx: start, endIdx: end }
  }, [totalRows, viewport.height, viewport.scrollTop])

  const visibleRows = diffResult.rows.slice(startIdx, endIdx)

  const handleScroll = () => {
    if (rafRef.current) return
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = 0
      const el = scrollerRef.current
      if (!el) return
      const nextTop = el.scrollTop
      setViewport(prev => {
        if (nextTop !== 0 && Math.abs(prev.scrollTop - nextTop) < ROW_HEIGHT * 2) return prev
        return { scrollTop: nextTop, height: el.clientHeight || prev.height }
      })
    })
  }

  return (
    <div ref={scrollerRef} className={css.scroller} onScroll={handleScroll}>
      {truncatedNotice && <p className={css.notice}>{truncatedNotice}</p>}
      <div
        className={css.diffCode}
        aria-label="代码变更对比"
        data-diff-view="true"
        style={{ height: totalHeight + 16, position: 'relative' }}
      >
        <div
          className={css.diffWindow}
          style={{ transform: `translateY(${startIdx * ROW_HEIGHT}px)` }}
        >
          {visibleRows.map((row, offset) => {
            const index = startIdx + offset
            const selected = highlightLine !== undefined && row.newLine === highlightLine
            const spans = row.kind === 'del'
              ? (row.oldLine !== null ? oldHighlighted?.[row.oldLine - 1] : undefined)
              : (row.newLine !== null ? newHighlighted?.[row.newLine - 1] : undefined)
            return (
              <div
                key={index}
                className={clsx(
                  css.diffRow,
                  row.kind === 'add' && css.diffAdd,
                  row.kind === 'del' && css.diffDel,
                )}
                data-line={row.newLine ?? undefined}
                data-old-line={row.oldLine ?? undefined}
                data-diff-kind={row.kind}
                data-highlighted={selected || undefined}
              >
                <span className={css.diffGutter} aria-hidden="true">
                  <span className={css.diffLineNo}>{row.oldLine ?? ''}</span>
                  <span className={css.diffLineNo}>{row.newLine ?? ''}</span>
                  <span className={css.diffSign}>{row.kind === 'add' ? '+' : row.kind === 'del' ? '−' : ' '}</span>
                </span>
                <code>{renderCodeSpans(spans, row.text)}</code>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
