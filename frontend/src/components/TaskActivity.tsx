import { useMemo, useRef, useState } from 'react'
import type { Session } from '../useSession.ts'
import { currentActivity } from '../activity.ts'
import css from './TaskActivity.module.css'

export function TaskActivity({session, id}: {
  session: Session
  id: string
}) {
  const activity = useMemo(() => currentActivity(session.events), [session.events])
  const dialog = useRef<HTMLDialogElement>(null)
  const [broken, setBroken] = useState<string>()
  const syncing = session.connection === 'reconnecting' || session.connection === 'disconnected'
  const task = session.task
  if (syncing || session.error) {
    const retrying = session.connection === 'reconnecting'
    return <div className={css.alert} data-sync-warning>
      <div className={css.bar}>
        <span role="status">{retrying ? '正在恢复连接，任务状态待同步，请勿重复发送。' : '暂时无法同步对话，请检查连接后重试。'}</span>
        <button type="button" onClick={session.reload}>立即重连</button>
      </div>
      {session.error && <details><summary>诊断详情</summary>{session.error}</details>}
    </div>
  }
  if (task?.task_id !== id || (task.status !== 'running' && task.status !== 'cancelling')) return null
  const phase = task.status === 'cancelling' ? '正在停止任务' : task.awaiting_approval ? '等待你确认操作' : activity.phase
  const image = activity.preview
  const src = image && '/agent/tasks/' + encodeURIComponent(id) + '/visual-artifacts/' + encodeURIComponent(image.id) + '/image'
  return <div className={css.bar} data-task-activity>
    {image && broken === image.id && <small>预览暂时无法加载</small>}
    {image && broken !== image.id && <>
      <button className={css.preview} type="button" onClick={() => dialog.current?.showModal()}
        aria-haspopup="dialog" title={image.name} aria-label={'查看预览 ' + image.name}>
      <img alt="" src={src}
        onError={() => setBroken(image.id)} />
        过程预览
      </button>
      <dialog ref={dialog} className={css.viewer} aria-label="过程预览">
        <div><span>{image.name}</span><button type="button" onClick={() => dialog.current?.close()}>关闭</button></div>
        <img alt={image.name} src={src} loading="lazy" />
      </dialog>
    </>}
    <div className={css.info}>
      <div role="status"><span className={css.dot} />{phase}</div>
      {activity.problem && <small>{activity.problem}</small>}
    </div>
  </div>
}
