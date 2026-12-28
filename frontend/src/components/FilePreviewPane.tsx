import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import clsx from 'clsx'
import { renderPreviewDiagram } from './PreviewDiagram.tsx'
import { FileTypeIcon, MarkdownText, writeClipboard } from '@deepseek-ai/dsh-client-ui-primitives'
import { type AgentEvent, type SkillPackage, type WorkspaceDocSnapshot } from '../api.ts'
import { useAgentApi, usePluginPagesSnapshot } from '../host/runtime.tsx'
import { markdownLabels } from '../dsh/markdown-labels.ts'
import { languageForPath, useCodeHighlighter } from '../dsh/ui-primitives/code-highlighting.ts'
import { t } from '../i18n.ts'
import {
  TEXT_PREVIEW_LIMIT,
  previewKind,
  previewModule,
  previewRevision,
  readPreviewText,
  studioUrl,
  type PreviewFile,
  type PreviewTheme,
} from '../filePreview.ts'
import { convertedOfficeFilename, isLegacyOfficeFile, officeLocalFileUrl } from '../officeRecentFiles.ts'
import { useReview } from './ReviewDesk.tsx'
import { buildInlineCodeDiff, findSessionFileChange, type InlineDiffResult } from '../filePreviewDiff.ts'
import { VirtualizedDiffView } from './VirtualizedDiffView.tsx'
import css from './FilePreviewPane.module.css'

const labels = markdownLabels(t)
const DIFF_HIGHLIGHT_LIMIT = 300 * 1024

interface DiffBaseline {
  readonly status: 'idle' | 'loading' | 'ready' | 'none'
  readonly oldText: string | null
  readonly source?: 'session' | 'git' | undefined
}

interface TextPreviewMeta {
  readonly diffStatus: DiffBaseline['status']
  readonly hasChanges: boolean
  readonly added: number
  readonly deleted: number
  readonly hunkCount: number
  readonly source?: 'session' | 'git' | undefined
}

function normalizeLf(value: string): string {
  return value.replace(/\r\n/gu, '\n').replace(/\r/gu, '\n')
}

function computeChangedLines(diffResult: InlineDiffResult | undefined): ReadonlyMap<number, 'add' | 'mod'> | undefined {
  if (!diffResult || !diffResult.hasChanges) return undefined
  const map = new Map<number, 'add' | 'mod'>()
  const rows = diffResult.rows
  let i = 0
  while (i < rows.length) {
    const row = rows[i]!
    if (row.kind === 'context') {
      i += 1
      continue
    }
    let hasDel = false
    const addedLines: number[] = []
    while (i < rows.length && rows[i]!.kind !== 'context') {
      const current = rows[i]!
      if (current.kind === 'del') hasDel = true
      else if (current.kind === 'add' && current.newLine !== null) addedLines.push(current.newLine)
      i += 1
    }
    const kind = hasDel ? 'mod' : 'add'
    for (const lineNo of addedLines) map.set(lineNo, kind)
  }
  return map.size > 0 ? map : undefined
}

/** Lightweight read-only code viewer (zero CodeMirror editor bundle; backend editing tools stay fully active). */
function ReadOnlyCodeView({
  text,
  filename,
  highlightLine,
  changedLines,
  truncatedNotice,
}: {
  text: string
  filename: string
  highlightLine?: number | undefined
  changedLines?: ReadonlyMap<number, 'add' | 'mod'> | undefined
  truncatedNotice?: string | undefined
}) {
  const highlight = useCodeHighlighter(text.length <= DIFF_HIGHLIGHT_LIMIT ? languageForPath(filename) : undefined)
  const highlightedHtml = useMemo(() => {
    if (!text || text.length > DIFF_HIGHLIGHT_LIMIT) return undefined
    return highlight(text)
  }, [highlight, text])

  const lines = useMemo(() => text.split('\n'), [text])

  return (
    <div className={css.scroller}>
      {truncatedNotice && <p className={css.noticeBanner}>{truncatedNotice}</p>}
      <div
        style={{
          fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
          fontSize: '12.5px',
          lineHeight: 1.6,
          padding: '10px 0',
          overflowX: 'auto',
        }}
      >
        {lines.map((line, idx) => {
          const lineNo = idx + 1
          const isTarget = highlightLine === lineNo
          const changeKind = changedLines?.get(lineNo)
          const htmlLine = highlightedHtml?.[idx]
          return (
            <div
              key={lineNo}
              style={{
                display: 'flex',
                padding: '0 14px 0 0',
                background: isTarget
                  ? 'var(--codex-active-pill)'
                  : changeKind === 'add'
                    ? 'color-mix(in srgb, var(--codex-diff-add-bg) 45%, transparent)'
                    : changeKind === 'mod'
                      ? 'color-mix(in srgb, var(--codex-amber-bg) 55%, transparent)'
                      : undefined,
                borderLeft: changeKind === 'add'
                  ? '3px solid var(--codex-diff-add)'
                  : changeKind === 'mod'
                    ? '3px solid var(--codex-amber-circle)'
                    : '3px solid transparent',
              }}
            >
              <span
                style={{
                  width: '48px',
                  flex: 'none',
                  textAlign: 'right',
                  paddingRight: '12px',
                  userSelect: 'none',
                  color: 'var(--codex-text-muted)',
                  opacity: 0.72,
                }}
              >
                {lineNo}
              </span>
              {htmlLine !== undefined ? (
                <span
                  style={{ whiteSpace: 'pre' }}
                  dangerouslySetInnerHTML={{ __html: htmlLine || '&nbsp;' }}
                />
              ) : (
                <span style={{ whiteSpace: 'pre' }}>{line || '\u00a0'}</span>
              )}
            </div>
          )
        })}
      </div>
    </div>
  )
}

function TextPreview({
  taskId,
  file,
  revision,
  markdown,
  markdownSourceMode,
  events,
  root,
  packages,
  diffEnabled,
  hunkCursor,
  onMeta,
}: {
  taskId?: string | undefined
  file: PreviewFile
  revision: string
  markdown: boolean
  markdownSourceMode: boolean
  events: readonly AgentEvent[]
  root: string
  packages: readonly SkillPackage[]
  diffEnabled: boolean
  hunkCursor: { index: number; seq: number }
  onMeta: (url: string, meta: TextPreviewMeta) => void
}) {
  const api = useAgentApi()
  const [doc, setDoc] = useState<WorkspaceDocSnapshot>()
  const [error, setError] = useState('')
  const [baseline, setBaseline] = useState<DiffBaseline>({ status: 'idle', oldText: null })

  const sessionChange = useMemo(
    () => (file.attachment ? undefined : findSessionFileChange(events, file.path, root)),
    [file.attachment, events, file.path, root],
  )
  const hasGitTool = useMemo(
    () => packages.some(pkg => pkg.id === 'git' && pkg.enabled && pkg.tools.includes('read_git')),
    [packages],
  )

  useEffect(() => {
    let cancelled = false
    const controller = new AbortController()
    setError('')

    const loadDoc = async () => {
      try {
        if (!file.attachment && taskId && typeof api.readWorkspaceDoc === 'function') {
          const snap = await api.readWorkspaceDoc(taskId, file.path)
          if (!cancelled) setDoc({ ...snap, text: normalizeLf(snap.text) })
          return
        }
        const loaded = await readPreviewText(file.url, controller.signal)
        if (!cancelled) {
          setDoc({
            path: file.path,
            text: normalizeLf(loaded.text),
            version: revision,
            bytes: loaded.text.length,
            line_ending: 'lf',
            truncated: loaded.truncated,
            binary: false,
            editable: false,
            readonly_reason: null,
          })
        }
      } catch (err) {
        if (!cancelled) setError(err instanceof Error ? err.message : String(err))
      }
    }

    void loadDoc()
    return () => { cancelled = true; controller.abort() }
  }, [api, file.attachment, file.path, file.url, revision, taskId])

  useEffect(() => {
    if (file.attachment) {
      setBaseline({ status: 'none', oldText: null })
      return
    }
    let cancelled = false
    setBaseline({ status: 'loading', oldText: null })

    const loadBaseline = async () => {
      if (sessionChange && taskId && typeof api.changeDiff === 'function') {
        try {
          const diff = await api.changeDiff(taskId, sessionChange.earliestTurn, 0, sessionChange.entryPath)
          if (cancelled) return
          if (!diff.binary && !diff.unavailable) {
            setBaseline({ status: 'ready', oldText: diff.oldText, source: 'session' })
            return
          }
        } catch {
          // Fall through to Git HEAD fallback.
        }
      }

      if (hasGitTool && root && typeof api.skillTool === 'function') {
        try {
          const gitFile = await api.skillTool<{ content?: string | null; binary?: boolean; too_large?: boolean }>(
            'git',
            'read_git',
            { workspace_root: root, view: 'file', path: file.path, commit: 'HEAD' },
          )
          if (cancelled) return
          if (!gitFile.binary && !gitFile.too_large && typeof gitFile.content === 'string') {
            setBaseline({ status: 'ready', oldText: gitFile.content, source: 'git' })
            return
          }
        } catch {
          // Not a git repo or file untracked at HEAD.
        }
      }

      if (!cancelled) setBaseline({ status: 'none', oldText: null })
    }

    void loadBaseline()
    return () => { cancelled = true }
  }, [api, file.attachment, file.path, hasGitTool, revision, root, sessionChange, taskId])

  const text = doc?.text ?? (error && baseline.status === 'ready' && sessionChange?.removed ? '' : undefined)

  const diffResult = useMemo<InlineDiffResult | undefined>(() => {
    if (text === undefined || baseline.status !== 'ready') return undefined
    return buildInlineCodeDiff(baseline.oldText, text)
  }, [baseline.oldText, baseline.status, text])

  const showingDiff = diffEnabled && Boolean(diffResult?.hasChanges)
  const changedLines = useMemo(() => computeChangedLines(diffResult), [diffResult])

  useEffect(() => {
    onMeta(file.url, {
      diffStatus: baseline.status,
      hasChanges: Boolean(diffResult?.hasChanges),
      added: diffResult?.added ?? 0,
      deleted: diffResult?.deleted ?? 0,
      hunkCount: diffResult?.hunkIndices.length ?? 0,
      source: baseline.source,
    })
  }, [baseline.source, baseline.status, diffResult, file.url, onMeta])

  const highlight = useCodeHighlighter(showingDiff ? languageForPath(file.name) : undefined)
  const newHighlighted = useMemo(() => {
    if (!showingDiff || !text || text.length > DIFF_HIGHLIGHT_LIMIT) return undefined
    return highlight(text)
  }, [highlight, showingDiff, text])

  const oldHighlighted = useMemo(() => {
    if (!showingDiff || !baseline.oldText || baseline.oldText.length > DIFF_HIGHLIGHT_LIMIT) return undefined
    return highlight(normalizeLf(baseline.oldText))
  }, [baseline.oldText, highlight, showingDiff])

  if (error && text === undefined) return <p className={css.notice} role="alert">无法读取文件 · {error}</p>
  if (text === undefined) return <p className={css.notice} role="status">正在读取…</p>

  const limitMiB = Math.round(TEXT_PREVIEW_LIMIT / (1024 * 1024))
  const truncatedNotice = doc?.binary
    ? '该文件为二进制或非 UTF-8 内容，当前仅只读展示'
    : doc?.truncated
      ? `文件超过 ${limitMiB} MiB，当前仅只读显示前 ${limitMiB} MiB`
      : undefined

  if (showingDiff && diffResult) {
    return (
      <VirtualizedDiffView
        diffResult={diffResult}
        highlightLine={file.line}
        hunkCursor={hunkCursor}
        autoScrollKey={`${file.url}:${revision}:diff`}
        newHighlighted={newHighlighted}
        oldHighlighted={oldHighlighted}
        truncatedNotice={truncatedNotice}
      />
    )
  }

  if (markdown && !markdownSourceMode) {
    return (
      <div className={css.scroller}>
        {truncatedNotice && <p className={css.notice}>{truncatedNotice}</p>}
        <div className={css.markdown}>
          <MarkdownText text={text} labels={labels} renderDiagram={renderPreviewDiagram} />
        </div>
      </div>
    )
  }

  return (
    <ReadOnlyCodeView
      text={text}
      filename={file.name}
      highlightLine={file.line}
      changedLines={changedLines}
      truncatedNotice={truncatedNotice}
    />
  )
}

function convertedStudioTarget(file: PreviewFile): { url: string; name: string } {
  if (!isLegacyOfficeFile(file.name)) return { url: file.url, name: file.name }
  const convertedUrl = file.diskPath
    ? officeLocalFileUrl(file.diskPath, true)
    : `${file.url}${file.url.includes('?') ? '&' : '?'}convert=1`
  return { url: convertedUrl, name: convertedOfficeFilename(file.name) }
}

function OfficeFrame({ file, owner, page, theme, revision }: {
  file: PreviewFile; owner: string; page: string; theme: PreviewTheme; revision: string
}) {
  const frame = useRef<HTMLIFrameElement>(null)
  const target = useMemo(() => convertedStudioTarget(file), [file])
  const [src] = useState(() => studioUrl(owner, page, 'preview', target.url, target.name, theme))
  const loadedRevision = useRef(revision)
  const [ready, setReady] = useState(false)
  const [error, setError] = useState('')
  const [unsupported, setUnsupported] = useState(false)
  const isCad = /\.(dwg|dxf)$/i.test(file.name)
  useEffect(() => {
    if (ready) return
    const timer = window.setTimeout(() => setUnsupported(true), isCad || isLegacyOfficeFile(file.name) ? 60_000 : 15_000)
    return () => window.clearTimeout(timer)
  }, [ready, file.name, isCad])
  useEffect(() => {
    const receive = (event: MessageEvent) => {
      if (event.origin !== location.origin || event.source !== frame.current?.contentWindow) return
      if (event.data?.type === 'quickagent:preview-escape' && frame.current?.getClientRects().length)
        window.dispatchEvent(new Event('quickagent:preview-escape'))
      if (event.data?.type === 'quickagent:preview-ready') { setReady(true); setError('') }
      if (event.data?.type === 'quickagent:preview-error' && typeof event.data.message === 'string') { setReady(true); setError(event.data.message) }
    }
    window.addEventListener('message', receive)
    return () => window.removeEventListener('message', receive)
  }, [])
  useEffect(() => {
    if (ready) frame.current?.contentWindow?.postMessage({ type: 'quickagent:theme', theme }, location.origin)
  }, [ready, theme])
  useEffect(() => {
    if (!ready || revision === loadedRevision.current) return
    loadedRevision.current = revision
    frame.current?.contentWindow?.postMessage({ type: 'quickagent:reload-file', file: target.url, name: target.name }, location.origin)
  }, [ready, revision, target.url, target.name])
  return <>
    {error ? <p className={css.notice} role="alert">{error}</p> : !ready && (unsupported || !isCad) && <p className={css.notice} role="status">{unsupported ? '预览耗时较长，可刷新文件重试或下载原件' : '正在加载文档预览…'}</p>}
    <iframe ref={frame} className={css.frame} title={file.name} src={src} sandbox="allow-scripts allow-same-origin"
      aria-hidden={(!ready && !isCad) || !!error} tabIndex={!ready || error ? -1 : undefined} style={(!ready && !isCad) || error ? { position: 'absolute', width: 1, height: 1, visibility: 'hidden' } : undefined} />
  </>
}

function ImagePreview({ file, revision }: { file: PreviewFile; revision: string }) {
  const [zoom, setZoom] = useState(100)
  const [failed, setFailed] = useState(false)
  const src = file.url + (file.url.includes('?') ? '&' : '?') + 'v=' + revision
  return <div className={css.scroller}>
    <div className={css.zoom} aria-label="图片缩放">
      <button type="button" aria-label="缩小" disabled={zoom <= 25} onClick={() => setZoom(z => z - 25)}>−</button>
      <button type="button" aria-label="重置缩放" onClick={() => setZoom(100)}>{zoom}%</button>
      <button type="button" aria-label="放大" disabled={zoom >= 400} onClick={() => setZoom(z => z + 25)}>+</button>
    </div>
    {failed ? <p className={css.notice} role="alert">无法读取图片</p>
      : <div className={css.image}><img src={src} alt={file.name} style={{ width: zoom + '%' }} onError={() => setFailed(true)} /></div>}
  </div>
}

/** Clean download card for Office / binary artifacts on lightweight Web & Cloud mode. */
function CloudArtifactCard({ file }: { file: PreviewFile }) {
  return (
    <div className={css.notice} style={{ gap: '12px', padding: '32px 20px' }}>
      <FileTypeIcon path={file.name} size={36} />
      <strong style={{ color: 'var(--codex-text-primary)', fontSize: '14px' }}>{file.name}</strong>
      <p style={{ margin: 0, maxWidth: '340px', lineHeight: 1.6 }}>
        Web 轻量化云端模式不加载本地办公创作台；AI 后端引擎仍完整支持读写与排版导出，可点击下方直接下载产物。
      </p>
      <a
        download={file.name}
        href={file.url}
        style={{
          display: 'inline-flex',
          alignItems: 'center',
          gap: '6px',
          padding: '7px 16px',
          borderRadius: '8px',
          background: 'var(--codex-blue-primary)',
          color: '#ffffff',
          textDecoration: 'none',
          fontWeight: 600,
          fontSize: '13px',
        }}
      >
        ↓ 下载文件
      </a>
    </div>
  )
}

export function FilePreviewPane({ taskId, files, active, hidden, theme, events, root, onSelect, onClose }: {
  taskId?: string | undefined
  files: readonly PreviewFile[]; active: string | undefined; hidden: boolean; theme: PreviewTheme
  events: readonly AgentEvent[]; root: string
  onSelect: (url: string) => void; onClose: (url: string) => void; onEdit?: (slot: string, file: PreviewFile) => void
}) {
  const { packages } = usePluginPagesSnapshot()
  const [refresh, setRefresh] = useState<Record<string, number>>({})
  const reviewRevision = useReview()?.changed ?? 0
  const [copied, setCopied] = useState('')
  const [diffEnabled, setDiffEnabled] = useState(false)
  const [markdownSourceByUrl, setMarkdownSourceByUrl] = useState<Record<string, boolean>>({})
  const [metaByUrl, setMetaByUrl] = useState<Record<string, TextPreviewMeta>>({})
  const [hunkCursorByUrl, setHunkCursorByUrl] = useState<Record<string, { index: number; seq: number }>>({})

  const handleMeta = useCallback((url: string, next: TextPreviewMeta) => {
    setMetaByUrl(prev => {
      const cur = prev[url]
      if (cur
        && cur.diffStatus === next.diffStatus
        && cur.hasChanges === next.hasChanges
        && cur.added === next.added
        && cur.deleted === next.deleted
        && cur.hunkCount === next.hunkCount
        && cur.source === next.source) return prev
      return { ...prev, [url]: next }
    })
  }, [])

  const jumpHunk = (url: string, hunkCount: number, delta: number) => {
    if (hunkCount <= 0) return
    setHunkCursorByUrl(state => {
      const current = state[url]
      const nextIndex = current
        ? (current.index + delta + hunkCount) % hunkCount
        : (delta < 0 ? hunkCount - 1 : 0)
      return { ...state, [url]: { index: nextIndex, seq: (current?.seq ?? 0) + 1 } }
    })
  }

  return <div className={css.root} hidden={hidden}>
    {!files.length && <p className={css.notice}>没有打开的文件</p>}
    {files.length > 0 && <div className={css.tabs} role="tablist" aria-label="打开的文件">
      {files.map(file => (
        <div key={file.url} className={css.tab} data-active={file.url === active || undefined}>
          <button type="button" role="tab" aria-selected={file.url === active} title={file.path} onClick={() => onSelect(file.url)}>
            <FileTypeIcon path={file.name} size={15} />
            <span>{file.name}</span>
          </button>
          <button type="button" title="关闭标签" aria-label={'关闭 ' + file.name} onClick={() => onClose(file.url)}>×</button>
        </div>
      ))}
    </div>}
    {files.map(file => {
      const selected = file.url === active
      const kind = previewKind(file.name)
      const module = kind === 'plugin' ? previewModule(file.name, packages) : undefined
      const revision = previewRevision(file, events, root) + '-' + (refresh[file.url] ?? 0) + (module?.slotId === 'word' ? '-' + reviewRevision : '')
      const isTextLike = kind === 'markdown' || kind === 'code'
      const meta = metaByUrl[file.url]
      const markdownSource = Boolean(markdownSourceByUrl[file.url])
      const hunkCursor = hunkCursorByUrl[file.url] ?? { index: 0, seq: 0 }
      if (!selected) return null
      return <section key={file.url} role="tabpanel" aria-label={file.name} className={css.viewer}>
        <div className={css.toolbar}>
          <span className={css.toolbarPath} title={file.path}>
            {file.path}{file.line ? ':' + file.line : ''}
          </span>
          <div className={css.actions}>
            {kind === 'markdown' && !file.attachment && (
              <button
                type="button"
                className={clsx(css.modeBtn, markdownSource && css.modeBtnActive)}
                title={markdownSource ? '切换为 Markdown 渲染预览' : '切换为源码只读视图'}
                onClick={() => setMarkdownSourceByUrl(prev => ({ ...prev, [file.url]: !prev[file.url] }))}
              >
                {markdownSource ? '预览' : '源码'}
              </button>
            )}
            {isTextLike && !file.attachment && (
              <div className={css.diffControls}>
                {meta?.hasChanges && (
                  <button
                    type="button"
                    className={css.diffStatsBtn}
                    title={meta.source === 'git' ? '点击切换 Git HEAD 变更对比' : '点击切换本会话变更对比'}
                    onClick={() => setDiffEnabled(v => !v)}
                  >
                    <span className={css.statAdd}>+{meta.added}</span>
                    <span className={css.statDel}>-{meta.deleted}</span>
                  </button>
                )}
                {diffEnabled && meta && meta.hunkCount > 1 && (
                  <span className={css.hunkNav}>
                    <button type="button" aria-label="上一处变更" title="上一处变更" onClick={() => jumpHunk(file.url, meta.hunkCount, -1)}>↑</button>
                    <button type="button" aria-label="下一处变更" title="下一处变更" onClick={() => jumpHunk(file.url, meta.hunkCount, 1)}>↓</button>
                  </span>
                )}
                <button
                  type="button"
                  role="switch"
                  aria-checked={diffEnabled}
                  className={clsx(css.diffSwitch, diffEnabled && css.diffSwitchOn)}
                  title={diffEnabled ? '切回只读代码视图' : '点击查看 Diff 变更对比'}
                  onClick={() => setDiffEnabled(v => !v)}
                >
                  <span className={css.switchTrack} aria-hidden="true"><span className={css.switchThumb} /></span>
                  <span>Diff</span>
                  {diffEnabled && meta && meta.diffStatus !== 'loading' && !meta.hasChanges && (
                    <span className={css.diffNoneTag}>无变更</span>
                  )}
                </button>
              </div>
            )}
            <button type="button" aria-label="刷新文件" title="刷新文件" onClick={() => setRefresh(state => ({ ...state, [file.url]: (state[file.url] ?? 0) + 1 }))}>↻</button>
            <button type="button" aria-label="复制路径" title="复制路径" onClick={() => void writeClipboard(file.path).then(ok => setCopied(ok ? file.url : ''))}>{copied === file.url ? '✓' : '⧉'}</button>
            <a download={file.name} href={file.url} aria-label="下载文件" title="下载文件">↓</a>
          </div>
        </div>
        {kind === 'image' ? <ImagePreview key={revision} file={file} revision={revision} />
          : isTextLike ? (
            <TextPreview
              taskId={taskId}
              file={file}
              revision={revision}
              markdown={kind === 'markdown'}
              markdownSourceMode={markdownSource}
              events={events}
              root={root}
              packages={packages}
              diffEnabled={diffEnabled}
              hunkCursor={hunkCursor}
              onMeta={handleMeta}
            />
          )
          : kind === 'plugin' && module ? <OfficeFrame key={module.owner + ':' + module.page + ':' + (refresh[file.url] ?? 0)} file={file} owner={module.owner} page={module.page} theme={theme} revision={module.slotId === 'cad-viewer' && file.url.includes('/attachments/') ? file.url : revision} />
          : <CloudArtifactCard file={file} />}
      </section>
    })}
  </div>
}
