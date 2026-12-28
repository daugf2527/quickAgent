import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Modal } from '../dsh/ui-primitives/Modal.tsx'
import { clientId, hub, HubError, meetingCode, meetingLink, type Account, type AuthMode,
  type Kind, type Meeting, type Message, type Room } from '../hubClient.ts'
import css from './HubModal.module.css'

const storageKey = 'qa.hub.v2.account'
const legacyKey = 'qa.hub.v1.device'
function saved(key: string): Account | undefined {
  try {
    const value = JSON.parse(localStorage.getItem(key) || 'null')
    if (value?.id && value.token && value.name) return value
  } catch { /* Storage may be disabled. */ }
}

const validName = (name: string) => /^[a-zA-Z0-9._\p{Script=Han}-]{1,32}$/u.test(name)
type Pending = { code: string } | undefined
type Props = {
  meeting: Pending
  setMeeting: React.Dispatch<React.SetStateAction<Pending>>
  open: boolean
  onClose: () => void
  onBadge: (count: number) => void
  onQuote: () => string
  onStage: (text: string) => boolean
}

export const HubModal = memo(function HubModal(props: Props) {
  const [available, setAvailable] = useState(false)
  const [account, setAccount] = useState(() => saved(storageKey))
  const [legacy, setLegacy] = useState(() => saved(legacyKey))
  const [mode, setMode] = useState<AuthMode>(legacy ? 'upgrade' : 'login')
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {
    const controller = new AbortController()
    hub.info(controller.signal).then(info => {
      if (info.version === 2 && !controller.signal.aborted) setAvailable(true)
    }).catch(() => {})
    return () => controller.abort()
  }, [])
  const { onBadge } = props
  useEffect(() => { if (available) onBadge(0) }, [available, account, onBadge])

  const reset = useCallback((session: Account, expired: boolean) => {
    try {
      if (saved(storageKey)?.token === session.token) localStorage.removeItem(storageKey)
    } catch { /* Already revoked on the server. */ }
    setAccount(current => current === session ? undefined : current)
    setMode('login')
    setName(expired ? session.name : '')
    setError(expired ? '登录已过期，请重新登录。' : '')
  }, [])

  async function authenticate(password: string) {
    if (busy) return
    if (!validName(name.trim())) return setError('账号格式不正确')
    if ([...password].length < 8 || [...password].length > 128) return setError('密码需为 8–128 个字符')
    setBusy(true)
    setError('')
    try {
      const { id, token, name: canonical } = await hub.authenticate(mode, name.trim(), password, legacy?.token)
      const next = { id, token, name: canonical }
      if (!id || !token || !canonical) throw new Error('Hub 账号响应无效')
      setAccount(next)
      if (mode === 'upgrade') setLegacy(undefined)
      try {
        localStorage.setItem(storageKey, JSON.stringify(next))
        if (mode === 'upgrade' && saved(legacyKey)?.token === legacy?.token) localStorage.removeItem(legacyKey)
      } catch { /* Keep this session in memory. */ }
    } catch (e) { setError(String(e)) } finally { setBusy(false) }
  }
  if (!available) return null
  if (account) return <Inbox key={account.id} {...props} account={account} reset={reset} />
  const labels = { login: '登录', register: '注册', upgrade: '升级旧账号' }
  return <Modal open={props.open} onClose={props.onClose} title="Hub" closeLabel="关闭" className={css.dialog!}>
    <form className={css.stack} data-testid="hub-auth" autoComplete="off" onSubmit={event => {
      event.preventDefault()
      const input = event.currentTarget.elements.namedItem('password') as HTMLInputElement
      void authenticate(input.value)
      input.value = ''
    }}>
      <span>同一个 Hub 账号可在网页和桌面端登录。</span>
      {props.meeting && <strong>登录后预览会议 {props.meeting.code}</strong>}
      <div className={css.row}>
        {(['login', 'register', 'upgrade'] as const).map(item => (item !== 'upgrade' || legacy) &&
          <button key={item} type="button" data-testid={`hub-mode-${item}`} aria-pressed={mode === item}
            disabled={busy} onClick={() => { setMode(item); setError('') }}>{labels[item]}</button>)}
      </div>
      {legacy && mode === 'upgrade' && <span>为旧设备「{legacy.name}」设置新账号和密码，保留此服务器上的历史记录。</span>}
      <input autoFocus required aria-label="账号" placeholder="账号" data-testid="hub-name" autoCapitalize="none"
        spellCheck={false} disabled={busy} value={name} onChange={e => setName(e.target.value)} />
      <small>1–32 个字符，可用中文、英文字母、数字和 . _ -，英文不区分大小写。</small>
      <input key={mode} required type="password" name="password" data-testid="hub-password" aria-label="密码"
        autoComplete="off" placeholder="密码（8–128 个字符）" disabled={busy} />
      {error && <span role="alert">{error}</span>}
      <button className={css.primary} data-testid={`hub-${mode}`} disabled={busy}>{labels[mode]}</button>
    </form>
  </Modal>
})

async function copy(value: string) {
  try {
    await navigator.clipboard.writeText(value)
    return
  } catch { /* HTTP or denied clipboard permission */ }
  const input = document.createElement('textarea')
  input.value = value
  input.style.position = 'fixed'
  input.style.opacity = '0'
  const previous = document.activeElement
  document.body.append(input)
  try {
    input.select()
    if (!document.execCommand('copy')) throw new Error('复制失败')
  } finally {
    input.remove()
    if (previous instanceof HTMLElement) previous.focus()
  }
}

type Draft = { text: string; kind: Kind; id?: string }
const empty: Draft = { text: '', kind: 'text' }

function Inbox({ account, open, onClose, onStage, onQuote, onBadge, reset, meeting, setMeeting }: Props & {
  account: Account; reset: (session: Account, expired: boolean) => void
}) {
  const [rooms, setRooms] = useState<Room[]>([])
  const [active, setActive] = useState<Meeting | null>(null)
  const [invitations, setInvitations] = useState<Meeting[]>([])
  const [preview, setPreview] = useState<Meeting>()
  const [colleague, setColleague] = useState('')
  useEffect(() => { setColleague('') }, [active?.room_id])
  const [notice, setNotice] = useState('')
  const [messages, setMessages] = useState<Message[]>([])
  const [preferred, select] = useState('')
  const selected = rooms.some(room => room.id === preferred) ? preferred : ''
  const [visible, setVisible] = useState(!document.hidden)
  useEffect(() => {
    const changed = () => setVisible(!document.hidden)
    document.addEventListener('visibilitychange', changed)
    return () => document.removeEventListener('visibilitychange', changed)
  }, [])
  const [seen, setSeen] = useState<Map<string, number>>(() => {
    try { return new Map<string, number>(JSON.parse(localStorage.getItem(`qa.hub.v2.read.${account.id}`) || '[]')) }
    catch { return new Map() }
  })
  const [code, setCode] = useState('')
  const [error, setError] = useState('')
  const [connection, setConnection] = useState('连接中…')
  const [busy, setBusy] = useState(false)
  const [drafts, setDrafts] = useState(new Map<string, Draft>())
  const generation = useRef(0)
  const refresh = useRef(() => {})
  const log = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    let after = 0, delay = 2000, timer = 0
    let pending = false, again = false
    async function poll() {
      if (signal.aborted) return
      if (pending) { again = true; return }
      clearTimeout(timer)
      pending = true
      try {
        do {
          again = false
          const version = generation.current
          const page = await hub.sync(account.token, after, signal)
          if (signal.aborted) return
          if (!Number.isSafeInteger(page.cursor) || page.cursor < after || (page.more && page.cursor === after)) throw new Error('同步游标无效')
          after = page.cursor
          if (version === generation.current) {
            setRooms(page.rooms)
            select(id => id || page.rooms[0]?.id || '')
            setActive(page.active)
            setInvitations(page.invitations)
          }
          if (page.messages.length) setMessages(old => [...old, ...page.messages])
          setConnection('已连接')
          delay = 2000
          if (!page.more && !again) break
        } while (!signal.aborted)
      } catch (e) {
        if (signal.aborted) return
        if (e instanceof HubError && e.status === 401) {
          reset(account, true)
          return
        }
        setConnection('连接中断，正在重试…')
        delay = Math.min(30000, delay * 2)
      } finally { pending = false }
      timer = window.setTimeout(poll, delay)
    }
    refresh.current = poll
    void poll()
    window.addEventListener('online', poll)
    return () => {
      controller.abort()
      clearTimeout(timer)
      window.removeEventListener('online', poll)
    }
  }, [account, reset])

  useEffect(() => {
    setPreview(undefined)
    if (!meeting) return
    const controller = new AbortController()
    const { signal } = controller
    setCode(meeting.code)
    setError('')
    setNotice('')
    hub.preview(account.token, meeting.code, signal).then(result => {
      if (!signal.aborted) setPreview(result)
    }).catch(e => {
      if (signal.aborted) return
      if (e instanceof HubError && e.status === 401) reset(account, true)
      else setError(String(e))
    })
    return () => controller.abort()
  }, [meeting, account, reset])

  useEffect(() => {
    const deadline = Math.min(active?.expires_at ?? Infinity, preview?.expires_at ?? Infinity,
      ...invitations.map(inv => inv.expires_at))
    if (!Number.isFinite(deadline)) return
    const timer = window.setTimeout(() => {
      const now = Date.now()
      setActive(item => item && item.expires_at <= now ? null : item)
      setInvitations(items => items.filter(item => item.expires_at > now))
      if (preview && preview.expires_at <= now) {
        setPreview(undefined)
        setError('会议邀请已过期。')
      }
    }, Math.max(0, deadline - Date.now()))
    return () => clearTimeout(timer)
  }, [active, preview, invitations])

  const thread = useMemo(() => messages.filter(m => m.room_id === selected), [messages, selected])
  const last = thread.at(-1)?.seq ?? 0
  const unread = new Map<string, number>()
  let count = invitations.length
  for (const m of messages) {
    if (m.from === account.id || m.seq <= (seen.get(m.room_id) ?? 0)) continue
    unread.set(m.room_id, (unread.get(m.room_id) ?? 0) + 1)
    count++
  }
  for (const room of rooms) {
    if (room.kind === 'meeting' && !seen.has(room.id) && !unread.has(room.id)) {
      unread.set(room.id, 1)
      count++
    }
  }
  useEffect(() => { onBadge(count) }, [count, onBadge])
  useEffect(() => {
    if (!open || !visible || !selected) return
    if (log.current) log.current.scrollTop = log.current.scrollHeight
    if (last <= (seen.get(selected) ?? -1)) return
    const next = new Map(seen).set(selected, last)
    setSeen(next)
    try { localStorage.setItem(`qa.hub.v2.read.${account.id}`, JSON.stringify([...next])) } catch { /* in-memory only */ }
  }, [open, visible, selected, last, account.id, seen])

  const draft = drafts.get(selected) ?? empty
  const tooLong = new TextEncoder().encode(draft.text).length > 16384
  const update = (value: Draft) => setDrafts(old => new Map(old).set(selected, value))
  async function run(action: () => Promise<void>, sync = true) {
    if (busy) return
    setBusy(true)
    setError('')
    setNotice('')
    try {
      await action()
      generation.current++
      if (sync) refresh.current()
    } catch (e) {
      if (e instanceof HubError && e.status === 401) reset(account, true)
      else setError(String(e))
    } finally { setBusy(false) }
  }
  function send() {
    if (!selected || !draft.text.trim() || tooLong) return
    void run(async () => {
      const id = draft.id ?? clientId()
      update({ ...draft, id })
      await hub.send(account.token, selected, id, draft.kind, draft.text)
      update({ text: '', kind: draft.kind })
    })
  }

  function decide(item: Meeting, accept: boolean) {
    void run(async () => {
      if (accept) select((await hub.accept(account.token, item)).room_id)
      else await hub.decline(account.token, item)
      setInvitations(list => list.filter(inv => inv.room_id !== item.room_id))
      if (meeting?.code === item.code) {
        setMeeting(current => current === meeting ? undefined : current)
        setPreview(undefined)
        setCode('')
      }
      setNotice(accept ? '已加入会议，主持人已成为好友。' : '已拒绝邀请。')
    })
  }
  function share(value: string) {
    void copy(value).then(() => setNotice('已复制'), () => setNotice(`请手动复制：${value}`))
  }
  const cards = preview && preview.code === meeting?.code
    ? [preview, ...invitations.filter(item => item.room_id !== preview.room_id)] : invitations
  if (!open) return null
  return <Modal open={open} onClose={onClose} title="Hub" closeLabel="关闭" className={css.dialog!}>
    <div className={css.stack} data-testid="hub-modal">
      <div className={css.row}>
        <strong>{account.name}</strong><small role="status">{connection}</small>
        <button disabled={busy} data-testid="hub-logout" onClick={() => run(async () => {
          await hub.logout(account.token)
          reset(account, false)
        }, false)}>退出登录</button>
      </div>
      <form className={css.row} onSubmit={e => {
        e.preventDefault()
        const parsed = meetingCode(code)
        if (!parsed) return setError('请输入 12 位会议号或本服务器的会议链接。')
        setMeeting({ code: parsed })
      }}>
        {!active && <button type="button" disabled={busy} data-testid="hub-create" onClick={() => run(async () => {
          const room = await hub.create(account.token)
          setActive(room)
          select(room.room_id)
        })}>创建会议</button>}
        <input aria-label="会议号或链接" placeholder="12 位会议号或链接" data-testid="hub-code" value={code}
          autoCapitalize="none" spellCheck={false} disabled={busy} onChange={e => {
            setMeeting(undefined)
            setCode(e.target.value)
          }} />
        <button disabled={busy || !code.trim()} data-testid="hub-preview">预览会议</button>
      </form>
      {notice && <span role="status" className={css.notice}>{notice}</span>}
      {!!cards.length && <section className={css.invites} aria-label="会议邀请">
        {cards.map(item => <div className={css.card} key={item.room_id} data-testid="hub-invitation">
          <strong>{item.host} 邀请你加入会议 <code>{item.code}</code></strong>
          <small>仅与主持人互加好友，可在会议群聊中查看加入后的消息。</small>
          <div className={css.row}>
            <button disabled={busy} className={css.primary} data-testid="hub-accept"
              onClick={() => decide(item, true)}>同意加入并加好友</button>
            <button disabled={busy} data-testid="hub-decline" onClick={() => decide(item, false)}>拒绝</button>
          </div>
        </div>)}
      </section>}
      {active && <section className={css.card} aria-label="我发起的会议">
        <div className={css.row}>
          <code data-testid="hub-invite-code">{active.code}</code>
          <button data-testid="hub-copy-code" onClick={() => share(active.code)}>复制号码</button>
          <button data-testid="hub-copy-link" onClick={() => share(meetingLink(active.code))}>复制链接</button>
        </div>
        <form className={css.row} onSubmit={e => {
          e.preventDefault()
          if (!validName(colleague.trim())) return setError('请输入有效的同事账号。')
          void run(async () => {
            await hub.invite(account.token, active.room_id, colleague.trim())
            setNotice(`已邀请 ${colleague.trim()}`)
            setColleague('')
          })
        }}>
          <input data-testid="hub-invite-name" aria-label="同事账号" placeholder="同事账号" value={colleague}
            disabled={busy} onChange={e => setColleague(e.target.value)} />
          <button data-testid="hub-invite" disabled={busy || !colleague.trim()}>发送邀请</button>
        </form>
        <div className={css.row}>
          <small>邀请至 {new Date(active.expires_at).toLocaleTimeString()}，停止后仍可聊天。</small>
          <button data-testid="hub-close-meeting" disabled={busy} onClick={() => run(async () => {
            await hub.close(account.token, active.room_id)
            setActive(null)
            setColleague('')
          })}>停止邀请</button>
        </div>
      </section>}
      {!rooms.length ? <small>创建会议邀请同事，或预览收到的会议邀请。</small> : <>
        <select data-testid="hub-room" aria-label="会话" value={selected} onChange={e => select(e.target.value)}>
          {!selected && <option value="">请选择会话</option>}
          {rooms.map(p => <option key={p.id} value={p.id}>
            {p.kind === 'direct' ? `私聊 · ${p.name} · ${p.online ? '在线' : '离线'}` : `会议 · ${p.name} · ${p.members} 人`}
            {unread.has(p.id) ? ` (${unread.get(p.id)} 未读)` : ''}
          </option>)}
        </select>
      </>}
      {selected && <>
        <div ref={log} role="log" className={css.log} data-testid="hub-log">
          {!thread.length && <small>暂无消息</small>}
          {thread.map(m => <article key={m.seq} data-kind={m.kind} data-own={m.from === account.id}>
            <small>{m.sender} · {m.kind === 'task' ? '任务' : '文本'} · {new Date(m.created_at).toLocaleString()}</small>
            <div dir="auto">{m.text}</div>
            {m.kind === 'task' && m.from !== account.id &&
              <button data-testid="hub-stage" onClick={() => {
                if (onStage(m.text)) { setError(''); onClose() }
                else setError('新会话已有草稿或附件，请先处理后再试。')
              }}>放入 Agent 新会话草稿</button>}
          </article>)}
        </div>
        <button data-testid="hub-quote" disabled={busy || !!draft.text} onClick={() => {
          const answer = onQuote()
          if (!answer) { setError('当前主会话没有可引用的已完成回复'); return }
          setError('')
          update({ kind: 'text', text: `【Agent 回复】\n${answer}` })
        }}>引用主会话的 Agent 回复</button>
        <textarea key={selected} rows={3} aria-label="消息内容" data-testid="hub-text" placeholder="输入消息…" value={draft.text}
          disabled={busy} onChange={e => update({ text: e.target.value, kind: draft.kind })} />
        <div className={css.row}>
          <select aria-label="消息类型" data-testid="hub-kind" disabled={busy} value={draft.kind}
            onChange={e => update({ text: draft.text, kind: e.target.value as Kind })}>
            <option value="text">文本</option><option value="task">任务</option>
          </select>
          <small>{tooLong ? '超出 16 KiB' : '任务不会自动执行'}</small>
          <button data-testid="hub-send" className={css.primary} disabled={busy || !selected || tooLong || !draft.text.trim()}
            onClick={send}>发送</button>
        </div>
      </>}
      {error && <span role="alert">{error}</span>}
    </div>
  </Modal>
}
