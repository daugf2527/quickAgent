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

import { useAgentApi } from '../host/runtime.tsx'
import { formatFileSize } from './RichFileIcon.tsx'
export function WorkspaceModal({ open, onClose, onAddWorkspace }: {
  open: boolean
  onClose: () => void
  onAddWorkspace: (path: string, title?: string, upload?: (project: string) => Promise<void>, resume?: string) => Promise<void>
}) {
  const [name, setName] = useState('')
  const [path, setPath] = useState('')
  const [typing, setTyping] = useState(false)
  const [picking, setPicking] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const nameEdited = useRef(false)
  const web = systemFolderPicker() === undefined
  const api = useAgentApi()
  const chooser = useRef<HTMLInputElement | null>(null)
  const [files, setFiles] = useState<File[]>([])
  const [resume,setResume] = useState<string>()
  const [done,setDone] = useState(0)
  const [bytes,setBytes] = useState(0)
  const control = useRef<AbortController | null>(null)
  const total = files.reduce((n,f) => n + f.size,0)
  const folder = files[0]?.webkitRelativePath.split('/')[0] ?? ''
  const completed = files.slice(0,done).reduce((n,f) => n + f.size,0)
  const choose = (list: FileList | null) => {
    if (!list?.length) return
    const next = Array.from(list).filter(f => !f.webkitRelativePath.split('/').some(part => part.startsWith('.')))
    const invalid = next.find(f => f.size > 100*1024*1024 || /[:\\]/.test(f.webkitRelativePath))
    if (!next.length || invalid) {
      setError(invalid ? invalid.name + ' 路径无效或超过 100 MiB' : '未找到可上传的文件')
      return
    }
    setFiles(next)
    setError(null)
    suggestName(next[0]!.webkitRelativePath.split('/')[0]!)
  }

  useEffect(() => {
    if (open) { setFiles([]); setResume(undefined); setDone(0); setBytes(0); setName(''); setPath(''); setTyping(false); setPicking(false); setError(null); nameEdited.current = false }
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

  const removeFolder = () => { setFiles([]); setPath(''); suggestName(''); setError(null) }

  const confirm = async () => {
    if (!name.trim()) { setError('请输入项目名称'); return }
    if ((!web || typing) && !path.trim()) { setError('请添加源文件夹'); return }
    const controller = new AbortController()
    control.current = controller
    setBusy(true)
    setError(null)
    try {
      await onAddWorkspace(path.trim(), name.trim(), async project => {
        setResume(project)
        for (let i = done; i < files.length; i++) {
          const file = files[i]!
          await api.importProjectFile(project,file,setBytes,controller.signal)
          setBytes(0)
          setDone(i + 1)
        }
      },resume)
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
        {web && !locked && !resume && <button type="button" className={css.change} onClick={() => { removeFolder(); setTyping(!typing) }}>{typing ? '从电脑上传' : '使用服务器目录'}</button>}
      </div>
      {web && <input type="file" hidden multiple aria-label="选择项目文件夹" ref={el => { chooser.current = el; el?.setAttribute('webkitdirectory','') }}
        onChange={event => { choose(event.currentTarget.files); event.currentTarget.value = '' }}/>}
      <div className={css.sourceBox}>
        {files.length ? <div className={css.picked}>
          <span className={css.pickedIcon}><IconFolderOpenRegular size={20} /></span>
          <span className={css.pickedText}>
            <strong>{folder}</strong>
            <small>{files.length} 个文件 · {formatFileSize(total)} · 不含隐藏文件</small>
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
          <div className={css.sourceHint}>{web ? '从电脑上传整个文件夹，保留目录结构' : '在此电脑上添加文件夹'}</div>
          <button className={css.addButton} type="button" disabled={locked} onClick={() => void pickFolder()}><FolderPlusIcon /> {web ? '选择文件夹' : '添加'}</button>
        </>}
      </div>
      {(busy || resume) && files.length > 0 && <div className={css.progress}>
        <span role="status">{done} / {files.length} 已保存 · {files[done] ? (busy ? bytes >= files[done]!.size ? '保存中 ' : '上传中 ' : '暂停于 ') + files[done]!.name : '导入完成'}</span>
        <progress aria-label="项目资料上传进度" max={total || files.length} value={total ? completed + bytes : done}/>
      </div>}
      {error && <p className={css.error} role="alert">{error}{resume ? '，已保存的文件会保留。' : ''}</p>}
      <div className={css.footer}>
        {busy && files.length > done ? <button type="button" className={css.cancel} onClick={() => control.current?.abort()}>暂停</button>
          : <button type="button" className={css.cancel} disabled={locked} onClick={onClose}>{resume ? '关闭' : '取消'}</button>}
        <button type="submit" className={css.create} disabled={locked}>{busy ? files.length ? '导入中…' : '正在创建…' : resume ? '继续导入' : '创建项目'}</button>
      </div>
    </form>
  </Modal>
}
