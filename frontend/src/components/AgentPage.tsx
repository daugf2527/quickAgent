import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from 'react'
import clsx from 'clsx'
import { BrandMark } from './BrandMark.tsx'
import { Menu } from '../dsh/ui-primitives/Menu.tsx'
import { FolderGlyph } from './FolderGlyph.tsx'
import { UiIcon } from './UiIcon.tsx'
import { PlanProgress } from './PlanProgress.tsx'
import { stripStudioViewContext } from '../plugins/studioContextText.ts'
import { ScrollToBottom, useScrollToBottom } from './ScrollToBottom.tsx'
import { ChatHistoryModal, flashCss, type HistoryJump } from './ChatHistoryModal.tsx'
import { taskTitle, workspaceName } from './Sidebar.tsx'
import { latestContextUsage } from './contextUsage.ts'
import { SkillPagesView } from './SkillPagesView.tsx'
import { ChatView } from './ChatView.tsx'
import { Composer } from './Composer.tsx'
import { ServiceCheck } from './ServiceCheck.tsx'
import { TaskActivity } from './TaskActivity.tsx'
import { FlowView } from './FlowView.tsx'
import type { OpenFilePreview } from '../filePreview.ts'
import { NEW_CHAT_DRAFT } from '../composerDraft.ts'
import root from '../dsh/conversation/ConversationRoot.module.css'
import welcomeCss from './Welcome.module.css'
import readonlyCss from '../dsh/subagent/SubagentReadOnlyComposer.module.css'
import { t } from '../i18n.ts'
import { chatItems, formatDuration } from '../model.ts'
import { useTaskDuration } from '../useTaskDuration.ts'
import type { AgentWorkspace } from '../useAgentWorkspace.ts'
import css from '../App.module.css'
import headerCss from './CodexHeader.module.css'

/** The class the history dialog's stylesheet gives a revealed row. */
const FLASH_CLASS: string = flashCss['flash'] ?? 'historyFlash'

/** Marks a revealed row for a moment, then lets it settle back. */
function flash(element: HTMLElement) {
  element.classList.remove(FLASH_CLASS)
  // Reading a layout value restarts the animation when the same row is revealed
  // twice, which classList alone would not.
  void element.offsetWidth
  element.classList.add(FLASH_CLASS)
  window.setTimeout(() => element.classList.remove(FLASH_CLASS), 1400)
}

interface PageProps {
  readonly workspace: AgentWorkspace
}

export function HeroPage({ workspace }: PageProps) {
  const currentWs = workspace.projects.find(project => project.path === workspace.activeWorkspace)?.path ?? ''
  const [open, setOpen] = useState(false)
  const anchor = useRef<HTMLButtonElement>(null)
  const picker = (
    <button
      type="button"
      ref={anchor}
      className={welcomeCss.workspace}
      title={currentWs || '选择项目'}
      aria-label="选择工作区"
      aria-haspopup="menu"
      aria-expanded={open}
      onClick={() => setOpen(value => !value)}
    >
      <span>{currentWs ? workspaceName(currentWs) : '选择项目'}</span>
      <UiIcon name="ChevronDown" size={13} />
    </button>
  )

  return (
    <main className={welcomeCss.page} data-phase="hero">
      <div className={welcomeCss.welcome}>
        <div className={welcomeCss.heading}>
          <div className={welcomeCss.emblem}>
            <BrandMark size={50} />
          </div>
          <h1 className={welcomeCss.title}>
            {workspace.sidebarMode === 'chat'
              ? '今天想聊点什么'
              : !currentWs
                ? '准备好开始新的代码任务了吗'
                : <>在 {picker} 开始</>}
          </h1>
          {workspace.sidebarMode === 'code' && !currentWs && picker}
          {workspace.sidebarMode === 'code' && (
            <Menu
              open={open}
              onClose={() => setOpen(false)}
              anchor={null}
              portal
              getAnchorRect={() => anchor.current?.getBoundingClientRect() ?? null}
              items={workspace.workspaces.map(path => ({
                id: path, label: workspaceName(path), icon: <FolderGlyph size={16} />,
              }))}
              selectedId={currentWs}
              onSelect={id => {
                setOpen(false)
                if (id === '::add_workspace') workspace.openFolderDialog()
                else workspace.selectWorkspace(id)
              }}
              footer={[{ id: '::add_workspace', label: '选择文件夹 / 添加工作区…', icon: <UiIcon name="Plus" /> }]}
            />
          )}
        </div>
        <div className={welcomeCss.composerWrap}>
          <ServiceCheck settings={workspace.settings} model={workspace.modelName ?? undefined} provider={workspace.modelProviderId} />
          <Composer {...{
            variant: 'hero',
            chatMode: workspace.sidebarMode === 'chat',
            draftKey: workspace.taskId ?? (workspace.sidebarMode === 'code' && currentWs ? `${NEW_CHAT_DRAFT}:${currentWs}` : NEW_CHAT_DRAFT),
            disabled: !workspace.ready,
            note: workspace.composerNote,
            running: false,
            workspacePath: currentWs,
            workspaces: workspace.workspaces,
            activeWorkspace: currentWs,
            onSelectWorkspace: workspace.selectWorkspace,
            onOpenAddWorkspace: workspace.openFolderDialog,
            onMountFolder: workspace.mountLocalFolder,
            modelName: workspace.modelName ?? undefined,
            modelProviderId: workspace.modelProviderId,
            reasoningEffort: workspace.reasoningEffort ?? undefined,
            fastMode: workspace.fastMode,

            settings: workspace.settings,
            onSelectModel: workspace.selectModel,
            onSetGenerationOptions: workspace.setGenerationOptions,
            onOpenSettings: workspace.openSettings,
            permissionMode: workspace.permissionMode,
            onSelectPermissionMode: workspace.selectPermissionMode,
            onSubmit: workspace.submit,
            onStop: undefined,
          }} />
        </div>
      </div>
    </main>
  )
}

export function SkillPackagesPage({ workspace, theme, onBack, onOpenInChat, onFilePreview }: {
  workspace: AgentWorkspace
  theme?: 'light' | 'dark' | undefined
  onBack: () => void
  onOpenInChat: (taskId: string) => void
  onFilePreview?: ((taskId: string, path: string, options?: { line?: number; url?: string }, root?: string) => void) | undefined
}) {
  return <main className={root.root} style={{ minHeight: 0 }}>
    <SkillPagesView
      workspaceRoot={workspace.activeWorkspace ?? workspace.info?.workspace ?? ''}
      stateWorkspaceRoot={workspace.info?.workspace ?? ''}
      onBack={onBack}
      theme={theme}
      sessions={workspace.allTasks}
      onOpenInChat={onOpenInChat}
      onFilePreview={onFilePreview}
    />
  </main>
}

export type Tab = 'chat' | 'flow' | 'skill-pages'

export function ConversationPage({
  workspace,
  tab,
  setTab,
  rightPanelOpen = true,
  onToggleRightPanel,
  onFilePreview,
}: PageProps & {
  readonly tab: Tab
  readonly setTab: Dispatch<SetStateAction<Tab>>
  readonly rightPanelOpen?: boolean | undefined
  readonly onToggleRightPanel?: (() => void) | undefined
  readonly onFilePreview?: OpenFilePreview | undefined
}) {
  const [historyOpen, setHistoryOpen] = useState(false)
  const scrollRef = useRef<HTMLDivElement>(null)
  const bodyRef = useRef<HTMLDivElement>(null)
  const composerRef = useRef<HTMLDivElement>(null)
  const followTail = useRef(true)
  const { away: tailHidden, jump: jumpToTail } = useScrollToBottom(scrollRef)
  const pendingJump = useRef<{ taskId: string | undefined; key: string; turn: number | undefined }>()
  // Reveals one row and reports whether it existed: a jump that arrives before
  // the transcript has rendered is retried rather than silently dropped.
  const scrollToMessage = useCallback((key: string, turn?: number, expect?: string | undefined): boolean => {
    const scroll = scrollRef.current
    if (scroll === null) return false
    // While another conversation loads, the previous transcript is still mounted;
    // its rows share sequence numbers, so only the right chat may answer.
    if (expect !== undefined) {
      const shown = scroll.querySelector<HTMLElement>('[data-chat-task]')?.dataset.chatTask
      if (shown !== expect) return false
    }
    // The transcript keys every rendered row by event kind and sequence.
    let message = scroll.querySelector<HTMLElement>('[data-event-seq="' + CSS.escape(key) + '"]')
    if (message === null && turn !== undefined && turn > 0) {
      // A reply folded into a collapsed process has no row of its own yet: reveal
      // the turn that holds it rather than pretending the jump failed.
      message = scroll.querySelector<HTMLElement>('[data-turn="' + turn + '"]')
    }
    if (message === null) {
      message = scroll.querySelector<HTMLElement>('[data-chat-turn-message="' + CSS.escape(key) + '"]')
    }
    if (message === null) return false
    followTail.current = false
    message.focus({ preventScroll: true })
    scroll.scrollTop += message.getBoundingClientRect().top - scroll.getBoundingClientRect().top - 12
    flash(message)
    return true
  }, [])
  // The chat width scales with the space the conversation actually has (the
  // window minus the sidebar and any open side panel), which CSS reads from
  // --dsh-conversation-column-width.
  useLayoutEffect(() => {
    const body = bodyRef.current
    if (body === null) return
    const scroll = scrollRef.current
    if (scroll === null) return
    let lastWidth: number | undefined
    const observer = new ResizeObserver(([entry]) => {
      if (entry === undefined) return
      const width = entry.contentBoxSize?.[0]?.inlineSize ?? entry.contentRect.width
      const rounded = Math.round(width)
      if (rounded === lastWidth) return
      lastWidth = rounded
      scroll.style.setProperty('--dsh-conversation-column-width', `${rounded}px`)
    })
    observer.observe(body)
    return () => observer.disconnect()
  }, [])
  useLayoutEffect(() => { followTail.current = true }, [workspace.taskId, tab])
  useLayoutEffect(() => {
    const scroll = scrollRef.current
    if (scroll !== null && followTail.current && tab === 'chat') scroll.scrollTop = scroll.scrollHeight
  }, [workspace.session.events, workspace.taskId, tab])
  useLayoutEffect(() => {
    const jump = pendingJump.current
    if (tab !== 'chat' || jump === undefined) return
    // Another conversation first has to load its events; the effect runs again
    // when they arrive, so the jump survives the wait instead of being lost.
    if (jump.taskId !== workspace.taskId) return
    if (scrollToMessage(jump.key, jump.turn, workspace.taskId)) pendingJump.current = undefined
  }, [tab, workspace.taskId, workspace.session.events.length, scrollToMessage])
  // The floating control clears the composer, which changes height as the draft
  // grows; the seat is measured instead of guessed so it never covers the input.
  useLayoutEffect(() => {
    const seat = composerRef.current
    const body = bodyRef.current
    if (seat === null || body === null) return
    const report = () => body.style.setProperty('--dsh-composer-height', `${Math.round(seat.getBoundingClientRect().height)}px`)
    report()
    const observer = new ResizeObserver(report)
    observer.observe(seat)
    return () => { observer.disconnect(); body.style.removeProperty('--dsh-composer-height') }
  }, [tab])
  useEffect(() => {
    const scroll = scrollRef.current
    const transcript = scroll?.firstElementChild
    if (!scroll || !transcript || tab !== 'chat') return
    // Streaming text grows between event batches; follow the rendered size
    // rather than jumping only when a network event arrives.
    const observer = new ResizeObserver(() => {
      if (followTail.current) scroll.scrollTop = scroll.scrollHeight
    })
    observer.observe(transcript)
    return () => observer.disconnect()
  }, [workspace.taskId, tab])

  const {
    task, parent, parentId, isChild, running, ready, canContinue,
    composerNote, session, openTask, submit, stop,
  } = workspace
  const durationInfo = useTaskDuration(session.events, task, running)
  const contextUsage = useMemo(() => latestContextUsage(session.events), [session.events])
  const currentTitle = task === undefined ? t('app.untitled') : taskTitle(task)
  const items = useMemo(() => chatItems(session.events, task), [session.events, task])
  const recentTurns = useMemo(() => items.filter(item => item.kind === 'user').slice(-2).map(item => ({
    key: item.key,
    text: stripStudioViewContext(item.text).trim().replace(/\s+/g, ' ') || item.attachments?.map(file => file.name).join('、') || '附件消息',
  })), [items])

  // Ctrl+F or Cmd+F opens the history dialog, the way it opens "find chat
  // content" in the chat apps this page is modelled on.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== 'f') return
      // ConversationPage stays mounted while hidden (Home <-> SSH keep-alive);
      // only capture Ctrl+F when the conversation view is actually visible.
      if (bodyRef.current === null || bodyRef.current.offsetParent === null) return
      event.preventDefault()
      setHistoryOpen(true)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const jumpToTurn = (key: string, turn?: number) => {
    if (tab === 'chat') {
      scrollToMessage(key, turn)
    } else {
      pendingJump.current = { taskId: workspace.taskId, key, turn }
      setTab('chat')
    }
  }
  // The history dialog reveals a row in the transcript. A row from another
  // conversation switches there first and reveals itself once it is on screen.
  const revealHistory = useCallback((jump: HistoryJump) => {
    setTab('chat')
    if (jump.task_id === workspace.taskId && tab === 'chat' && scrollToMessage(jump.key, jump.turn, workspace.taskId)) return
    // Queue it for the pending-jump effect, which waits for the transcript.
    pendingJump.current = { taskId: jump.task_id, key: jump.key, turn: jump.turn }
    if (jump.task_id !== workspace.taskId) workspace.openTask(jump.task_id)
    else scrollToMessage(jump.key, jump.turn, workspace.taskId)
  }, [tab, workspace.taskId, workspace.openTask, scrollToMessage])
  // A summary file link reveals the inspector when it is closed; the toggle is
  // only asked to open, so a click never folds a panel the user is reading.
  const revealRightPanel = () => {
    if (!rightPanelOpen) onToggleRightPanel?.()
  }

  return (
    <main className={root.root} data-phase="active">
      {/* Codex-style Top Header: [ 📄 Clarify request ]  [ 对话 | 流程图 ]  [ 耗时 12s | ⧉ | ... ] */}
      <header className={headerCss.header}>
        {/* Left: Document icon + Session title */}
        <div className={headerCss.titleArea}>
          <span className={headerCss.titleIcon}>
            <UiIcon name="Doc" size={15} />
          </span>
          {recentTurns.length === 0 ? (
            <span className={headerCss.titleText} title={currentTitle}>
              {isChild && parent ? `${taskTitle(parent)} / ` : ''}{currentTitle}
            </span>
          ) : (
            <nav className={headerCss.turnList} aria-label="最近对话轮次">
              {recentTurns.map(({ key, text }, index) => {
                const label = index === recentTurns.length - 1 ? '当前轮' : '上一轮'
                return (
                  <button type="button" key={key} className={headerCss.turnButton} title={text} onClick={() => jumpToTurn(key)}>
                    <span className={headerCss.turnLabel}>{label}</span>
                    <span className={headerCss.titleText}>{text}</span>
                  </button>
                )
              })}
            </nav>
          )}
        </div>

        {/* Center: Clean Segmented Pill Tabs */}
        <div className={headerCss.tabPillGroup} role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'chat'}
            className={clsx(headerCss.tabPill, tab === 'chat' && headerCss.tabPillActive)}
            onClick={() => setTab('chat')}
          >
            对话
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'flow'}
            className={clsx(headerCss.tabPill, tab === 'flow' && headerCss.tabPillActive)}
            onClick={() => setTab('flow')}
          >
            流程图
          </button>
        </div>

        {/* Right: Duration badge, History search, Right Panel Toggle */}
        <div className={headerCss.rightUtils}>
          <button
            type="button"
            className={headerCss.iconBtn}
            title="查找聊天记录与素材（Ctrl+F）"
            aria-label="查找聊天记录与素材"
            onClick={() => setHistoryOpen(true)}
          >
            <UiIcon name="Search" size={15} />
          </button>
          {durationInfo.currentTurnDurationMs !== undefined && (
            <div className={headerCss.durationBadge}>
              {durationInfo.isRunning && <span className={headerCss.liveDot} />}
              <span>{durationInfo.isRunning ? '进行中' : '耗时'} {formatDuration(durationInfo.currentTurnDurationMs)}</span>
            </div>
          )}

          {/* Toggle Right Inspector Panel (Matches split icon in screenshot) */}
          {onToggleRightPanel && (
            <button
              type="button"
              className={clsx(headerCss.iconBtn, rightPanelOpen && headerCss.iconBtnActive)}
              title={rightPanelOpen ? '隐藏右侧检查器' : '显示右侧检查器'}
              onClick={onToggleRightPanel}
            >
              <UiIcon name="RightPanel" size={15} />
            </button>
          )}

        </div>
      </header>

      <div ref={bodyRef} className={root.body}>
        <div
          ref={scrollRef}
          className={root.scrollBody}
          data-conversation-scroll
          onScroll={(event) => {
            const box = event.currentTarget
            followTail.current = box.scrollHeight - box.scrollTop - box.clientHeight < 80
          }}
        >
          <div className={css.session} data-slot="conversation.session" style={tab === 'flow' ? { height: '100%', flex: 1, display: 'flex', flexDirection: 'column' } : undefined}>
            <div className={root.viewArea} style={tab === 'flow' ? { height: '100%', flex: 1, minHeight: 520, display: 'flex' } : undefined}>
              {tab === 'chat'
                ? <ChatView events={session.events} history={session.history} projectedItems={items} task={task} running={running} onOpenTask={openTask} onChangesUpdated={session.reload} onRevealRightPanel={revealRightPanel} onFilePreview={onFilePreview}
                  onAnswerQuestion={canContinue && !isChild ? label => submit(label, workspace.permissionMode) : undefined} />
                : <FlowView taskId={workspace.taskId} events={session.events} task={task} running={running} />}
            </div>
          </div>
          {tab === 'chat' && (
            <ScrollToBottom
              show={tailHidden}
              onJump={() => { followTail.current = true; jumpToTail() }}
              className={css.backToBottom}
            />
          )}
          <div ref={composerRef} className={root.composerSeat}>
            {!isChild && <ServiceCheck muted={!!session.error || session.connection === 'reconnecting'} settings={workspace.settings} model={workspace.modelName ?? undefined} provider={workspace.modelProviderId} />}
            {workspace.taskId && <TaskActivity key={'activity:' + workspace.taskId} session={session} id={workspace.taskId} />}
            {session.error && <div className={css.connectionError} role="alert">
              <span>{session.error}</span>
              <button type="button" onClick={session.reload}>重新连接</button>
            </div>}
            {tab === 'chat' && <PlanProgress key={workspace.taskId ?? 'plan'} events={session.events} variant="dock" running={running} taskStatus={task?.status} />}

            {isChild
              ? (
                  <div className={readonlyCss.frame}>
                    <span>{t('app.childReadonly')}</span>
                    <button
                      type="button"
                      className={css.readonlyAction}
                      onClick={() => { openTask(parentId) }}
                    >
                      {t('app.backToParent')}
                    </button>
                  </div>
                )
              : <Composer {...{
                  variant: 'composer',
                  // The text follows the session, not the box: come back and it is still there.
                  draftKey: workspace.taskId ?? NEW_CHAT_DRAFT,
                  // A running turn still takes messages: interjections or a queue.
                  disabled: !ready || (!canContinue && !running),
                  note: composerNote,
                  running,
                  workspacePath: workspace.activeWorkspace ?? workspace.info?.workspace,
                  workspaces: workspace.workspaces,
                  activeWorkspace: workspace.activeWorkspace,
                  onSelectWorkspace: workspace.selectWorkspace,
                  onOpenAddWorkspace: workspace.openFolderDialog,
            onMountFolder: workspace.mountLocalFolder,
                  modelName: workspace.modelName ?? undefined,
                  modelProviderId: workspace.modelProviderId,
                  reasoningEffort: workspace.reasoningEffort ?? undefined,
                  fastMode: workspace.fastMode,

                  settings: workspace.settings,
                  onSelectModel: workspace.selectModel,
                  onSetGenerationOptions: workspace.setGenerationOptions,
                  onOpenSettings: workspace.openSettings,
                  permissionMode: workspace.permissionMode,
                  onSelectPermissionMode: workspace.selectPermissionMode,
                  onSubmit: submit,
                  onStop: stop,
                  onInterject: workspace.interject,
                  contextUsage,
                }} />}
          </div>
        </div>
      </div>

      <ChatHistoryModal
        open={historyOpen}
        onClose={() => setHistoryOpen(false)}
        taskId={workspace.taskId}
        taskTitle={currentTitle}
        onJump={revealHistory}
        onFilePreview={onFilePreview}
      />
    </main>
  )
}
