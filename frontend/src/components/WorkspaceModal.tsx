import { useEffect, useRef, useState } from 'react'
import { Modal } from '../dsh/ui-primitives/Modal.tsx'
import { IconCloseOutlineRegular, IconFolderOpenRegular } from '@deepseek-ai/dsh-client-ui-primitives'
import { systemFolderPicker } from '../desktopFolder.ts'
import { workspaceName } from './Sidebar.tsx'
import css from './WorkspaceModal.module.css'

const ignoreClose = () => {}

function FolderPlusIcon() {
  return <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />
    <path d="M12 10.5v5M9.5 13h5" />
  </svg>
}

import { formatFileSize } from './RichFileIcon.tsx'
import {
  filesFromDirectoryInput, formatBytesCompact, PROJECT_MAX_FILE_BYTES,
  syncLocalFolder, type FolderSyncProgress, type LocalFolderEntry,
} from '../localFolderSync.ts'
export function WorkspaceModal({ open, onClose, onAddWorkspace, cloud = false }: {
  cloud?: boolean
  open: boolean
  onClose: () => void
  onAddWorkspace: (path: string, title?: string, upload?: (project: string) => Promise<void>, resume?: string, createDirectory?: boolean) => Promise<void>
}) {
  const [name, setName] = useState('')
  const [path, setPath] = useState('')
  const [createDirectory, setCreateDirectory] = useState(false)
  const [folder, setFolder] = useState('')
  const [typing, setTyping] = useState(false)
  const [picking, setPicking] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const nameEdited = useRef(false)
  const web = systemFolderPicker() === undefined
  const chooser = useRef<HTMLInputElement | null>(null)
  const [entries, setEntries] = useState<LocalFolderEntry[]>([])
  const [skippedCount, setSkippedCount] = useState(0)
  const [resume,setResume] = useState<string>()
  const [syncProgress, setSyncProgress] = useState<FolderSyncProgress | undefined>()
  const control = useRef<AbortController | null>(null)
  const total = entries.reduce((n, e) => n + e.file.size, 0)
  const choose = (list: FileList | null) => {
    if (!list?.length) return
    const picked = filesFromDirectoryInput(list)
    const oversized = Array.from(list).find(f => f.size > PROJECT_MAX_FILE_BYTES)
    if (oversized) {
      setError(`${oversized.name} 超过 1 GiB 上限`)
      return
    }
    if (!picked.files.length) {
      setError('未找到可同步的有效工程文件')
      return
    }
    setEntries(picked.files)
    setFolder(picked.folderName)
    setSkippedCount(picked.skippedCount)
    setSyncProgress(undefined)
    setError(null)
    suggestName(picked.folderName)
  }

  useEffect(() => {
    if (open) { setEntries([]); setFolder(''); setSkippedCount(0); setSyncProgress(undefined); setResume(undefined); setName(''); setPath(''); setTyping(false); setCreateDirectory(false); setPicking(false); setError(null); nameEdited.current = false }
  }, [open])

  // The folder's name stands in as the project name until the user types their own.
  const suggestName = (folder: string) => { if (!nameEdited.current) setName(folder.trim() === '' ? '' : workspaceName(folder)) }

  const pickFolder = async () => {
    const pick = systemFolderPicker()
    if (pick === undefined) { chooser.current?.click(); return }
    setPicking(true)
    setError(null)
    try {
      const folder = await pick('选择项目文件夹')
      if (folder !== null) { setPath(folder); suggestName(folder) }
    } catch (cause) {
      setTyping(true)
      setError(`无法打开系统文件夹窗口，请输入文件夹路径（${cause instanceof Error ? cause.message : String(cause)}）`)
    } finally { setPicking(false) }
  }

  const removeFolder = () => { setEntries([]); setFolder(''); setSkippedCount(0); setSyncProgress(undefined); setPath(''); suggestName(''); setError(null) }

  const confirm = async () => {
    if (busy || picking) return
    if (createDirectory && !folder.trim()) { setError('请输入新文件夹名称'); return }
    const title = name.trim() || (createDirectory && !nameEdited.current ? folder.trim() : '')
    if (!title) { setError('请输入项目名称'); return }
    if (!createDirectory && (!web || typing) && !path.trim()) { setError('请添加源文件夹'); return }
    const controller = new AbortController()
    control.current = controller
    setBusy(true)
    setError(null)
    try {
      if (createDirectory) {
        await onAddWorkspace(folder, title, undefined, undefined, true)
      } else {
        await onAddWorkspace(path.trim(), title, entries.length ? async project => {
          setResume(project)
          await syncLocalFolder({
            target: { path: project },
            folderName: folder || title,
            entries,
            signal: controller.signal,
            onProgress: setSyncProgress,
          })
        } : undefined, resume, false)
      }
      onClose()
    }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)) }
    finally { setBusy(false); control.current = null }
  }

  const locked = busy || picking
  return <Modal open={open} onClose={locked ? ignoreClose : onClose} title="创建项目" headless className={css.dialog!}>
    <form className={css.form} onSubmit={event => { event.preventDefault(); void confirm() }}>
      <div className={css.header}>
        <h2>创建项目</h2>
        <button className={css.close} type="button" aria-label="关闭" disabled={locked} onClick={onClose}><IconCloseOutlineRegular size={18} /></button>
      </div>
      <label className={css.nameField}>
        <span className={css.nameIcon}><IconFolderOpenRegular size={19} /></span>
        <input autoFocus disabled={locked || !!resume} aria-label="项目名称" placeholder="项目名称" value={name} onChange={event => { nameEdited.current = true; setName(event.target.value); setError(null) }} />
      </label>
      <div className={css.sourceLabel}>{web ? '项目资料（可选）' : '源文件夹'}
        {web && !locked && !resume && <button type="button" className={css.change} onClick={() => { removeFolder(); setCreateDirectory(false); setTyping(!typing) }}>{typing ? '从电脑上传' : '使用服务器目录'}</button>}
      </div>
      {cloud && typing && <label className={css.newFolder}>
        <input type="checkbox" checked={createDirectory} disabled={locked} onChange={event => {
          setCreateDirectory(event.target.checked)
          suggestName(event.target.checked ? folder : path)
          setError(null)
        }} />
        在服务器工作区下新建文件夹
      </label>}
      {web && <input type="file" hidden multiple aria-label="选择项目文件夹" ref={el => { chooser.current = el; el?.setAttribute('webkitdirectory','') }}
        onChange={event => { choose(event.currentTarget.files); event.currentTarget.value = '' }}/>}
      <div className={css.sourceBox}>
        {createDirectory ? <div className={css.pathArea}>
          <label htmlFor="project-folder-name">新文件夹名称（仅填写名称，不含路径）</label>
          <input id="project-folder-name" autoFocus placeholder="例如 my-project" value={folder} disabled={locked}
            onChange={event => { setFolder(event.target.value); suggestName(event.target.value); setError(null) }} />
        </div> : entries.length ? <div className={css.picked}>
          <span className={css.pickedIcon}><IconFolderOpenRegular size={20} /></span>
          <span className={css.pickedText}>
            <strong>{folder}</strong>
            <small>{entries.length} 个有效文件 · {formatFileSize(total)}{skippedCount > 0 ? ` · 已忽略 ${skippedCount} 个临时/隐藏文件` : ''}</small>
          </span>
          {!locked && !resume && <button type="button" className={css.remove} aria-label="移除文件夹" onClick={removeFolder}><IconCloseOutlineRegular size={14}/></button>}
        </div> : path !== '' && !typing ? <div className={css.picked}>
          <span className={css.pickedIcon}><IconFolderOpenRegular size={20} /></span>
          <span className={css.pickedText}>
            <strong>{workspaceName(path)}</strong>
            <small title={path}>{path}</small>
          </span>
          <button className={css.change} type="button" disabled={locked} onClick={() => void pickFolder()}>更换</button>
          <button className={css.remove} type="button" aria-label="移除文件夹" disabled={locked} onClick={removeFolder}><IconCloseOutlineRegular size={14} /></button>
        </div> : typing ? <div className={css.pathArea}>
          <label htmlFor="project-folder-path">{web ? '服务器文件夹路径' : '文件夹路径'}</label>
          <input id="project-folder-path" autoFocus disabled={locked} placeholder="输入或粘贴文件夹的完整路径" value={path}
            onChange={event => { setPath(event.target.value); setError(null) }} onBlur={() => suggestName(path)} />
        </div> : <>
          <div className={css.sourceHint}>{web ? '选择整个资料夹（支持单文件 1 GiB，已传公共大资料 SHA-256 零流量秒复用）' : '在此电脑上添加文件夹'}</div>
          <button className={css.addButton} type="button" disabled={locked} onClick={() => void pickFolder()}><FolderPlusIcon /> {web ? '选择文件夹' : '添加'}</button>
        </>}
      </div>
      {(busy || resume) && entries.length > 0 && (() => {
        const sp = syncProgress
        const reused = (sp?.casHits ?? 0) + (sp?.alreadyPresent ?? 0)
        const reuseStr = reused > 0 ? `秒传复用 ${reused} 份（省 ${formatBytesCompact(sp?.savedBytes ?? 0)}）` : ''
        const pct = sp?.phase === 'ready'
          ? 100
          : sp?.phase === 'hashing'
            ? Math.round((sp.hashedFiles / Math.max(1, sp.totalFiles)) * 100)
            : sp?.phase === 'uploading'
              ? Math.round((sp.uploadedBytes / Math.max(1, sp.missingBytes)) * 100)
              : 0
        const speedStr = sp && sp.speedBytesPerSec > 0 ? `${formatBytesCompact(sp.speedBytesPerSec)}/s` : ''
        const msg = !sp
          ? '准备计算文件指纹…'
          : sp.phase === 'hashing'
            ? `指纹扫描 ${sp.hashedFiles}/${sp.totalFiles} · ${sp.currentFile ?? ''}`
            : sp.phase === 'negotiating'
              ? '核对服务器秒传缓存…'
              : sp.phase === 'ready'
                ? [`同步完成（${sp.totalFiles} 份）`, reuseStr].filter(Boolean).join(' · ')
                : [reuseStr, `正在同步 ${sp.uploadedFiles}/${sp.missingFiles} 份 (${pct}%)`, speedStr].filter(Boolean).join(' · ')
        return (
          <div className={css.progress}>
            <span role="status">{msg}</span>
            <progress aria-label="项目资料同步进度" max={100} value={pct}/>
          </div>
        )
      })()}
      {error && <p className={css.error} role="alert">{error}{resume ? '，已上传分片会保留，点击继续导入可断点续传。' : ''}</p>}
      <div className={css.footer}>
        {busy && entries.length > 0 ? <button type="button" className={css.cancel} onClick={() => control.current?.abort()}>暂停</button>
          : <button type="button" className={css.cancel} disabled={locked} onClick={onClose}>{resume ? '关闭' : '取消'}</button>}
        <button type="submit" className={css.create} disabled={locked}>{busy ? entries.length ? '同步中…' : '正在创建…' : resume ? '继续导入' : '创建项目'}</button>
      </div>
    </form>
  </Modal>
}
