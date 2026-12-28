import { useCallback, useState, useSyncExternalStore } from 'react'
import clsx from 'clsx'
import {
  addAttachments, attachmentsOf, clearAttachments, removeAttachment, subscribeAttachments,
  type DraftAttachment,
} from '../composerAttachments.ts'
import { RichFileIcon, fileVisualMeta, formatFileSize } from './RichFileIcon.tsx'
import css from './Attachments.module.css'

export interface AttachmentRef { attachmentId: string; name: string; bytes: number; mediaType?: string; width?: number; height?: number }
export type UploadState = { file: File; percent: number; phase: 'uploading' | 'processing' | 'ready' | 'sending' }
export interface AttachmentSubmission { engineering?: import('../api.ts').EngineeringSelection; files: readonly File[]; signal: AbortSignal; requestId: string; onProgress: (state: UploadState) => void; folderKey?: string | undefined }

/**
 * The files a session has picked but not sent. They belong to the session, not
 * to the box that shows them: leaving to read another chat (or another page)
 * and coming back finds the picture still attached, and going elsewhere starts
 * clean. Previews are released when a file is removed or the message is sent.
 */
export function useAttachmentDraft(key: string, extensions?: readonly string[]) {
  const items = useSyncExternalStore(subscribeAttachments, () => attachmentsOf(key), () => attachmentsOf(key))
  const [error, setError] = useState('')
  const add = useCallback((files: Iterable<File>) => { setError(addAttachments(key, files, extensions)) }, [key, extensions])
  const remove = useCallback((id: string) => { removeAttachment(key, id) }, [key])
  /** Forget a session's files; a send that ends after a switch forgets the sender's. */
  const clear = useCallback((from: string = key) => { clearAttachments(from); if (from === key) setError('') }, [key])
  return { items, add, remove, clear, error }
}

export function AttachmentRail({
  items,
  onRemove,
  disabled = false,
  progress,
}: {
  items: readonly DraftAttachment[]
  onRemove: (id: string) => void
  disabled?: boolean
  progress?: UploadState | undefined
}) {
  if (items.length === 0) return null
  return (
    <div className={css.rail} aria-label="待发送附件">
      {items.map((item, index) => {
        const active = progress ? items.findIndex(i => i.file === progress.file) : -1
        const phase = active < 0 ? undefined : index < active ? 'ready' : index > active ? 'queued' : progress?.phase
        const percent = progress?.percent ?? 0
        const label = phase === 'uploading' ? '上传中 ' + percent + '%' : phase === 'processing' ? '服务器处理中' :
          phase === 'sending' ? '发送中' : phase === 'ready' ? '已上传' : phase === 'queued' ? '等待上传' : ''
        const meter = phase === 'uploading' || phase === 'processing' || phase === 'sending'
          ? <span className={css.track} role="progressbar" aria-label={item.file.name} aria-valuetext={label}
              aria-valuenow={phase === 'uploading' ? percent : undefined}>
              <span className={phase === 'uploading' ? css.fill : css.busy} style={phase === 'uploading' ? {width: percent + '%'} : undefined}/>
            </span> : null
        if (item.preview) {
          return (
            <div key={item.id} className={css.imageChip} title={`${item.file.name} · ${formatFileSize(item.file.size)}`}>
              <img src={item.preview} alt={item.file.name} className={css.imageThumb} />
              {label && <span className={css.imageStatus}>{phase === 'uploading' ? percent + '%' : phase === 'processing' ? '处理中' : label}</span>}
              {meter}
              <button
                type="button"
                className={clsx(css.removeBtn, css.imageRemoveBtn)}
                aria-label={`移除 ${item.file.name}`}
                title="移除"
                onClick={() => onRemove(item.id)}
                disabled={disabled}
              >
                ×
              </button>
            </div>
          )
        }
        const meta = fileVisualMeta(item.file.name)
        const sizeLabel = formatFileSize(item.file.size)
        return (
          <div key={item.id} className={css.fileChip} title={item.file.name}>
            <span className={css.iconTile} data-tone={meta.tone}>
              <RichFileIcon path={item.file.name} size={22} />
            </span>
            <div className={css.meta}>
              <span className={css.name}>{item.file.name}</span>
              <span className={css.sub}>{label ? <><span className={css.state}>{label}</span> · {sizeLabel}</> : <>{meta.label}{sizeLabel ? ` · ${sizeLabel}` : ''}</>}</span>
              {meter}
            </div>
            <button
              type="button"
              className={css.removeBtn}
              aria-label={`移除 ${item.file.name}`}
              title="移除"
              onClick={() => onRemove(item.id)}
              disabled={disabled}
            >
              ×
            </button>
          </div>
        )
      })}
    </div>
  )
}
