import { HistoryRow, HistoryStart } from './HistoryWindow.tsx'
import type { HistoryPager } from '../useSession.ts'
import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import clsx from 'clsx'
import {
  IconCheckOutlineRegular,
  IconChevronDownOutlineRegular,
  IconChevronRightOutlineRegular,
  IconCopyOutlineRegular,
  MarkdownDelegateProvider,
  MarkdownText,
  StateDot,
  TextShimmer,
  Toast,
  Tooltip,
  projectUserText,
} from '@deepseek-ai/dsh-client-ui-primitives'
import { useAgentApi } from '../host/runtime.tsx'
import { RecheckEvidence } from './RecheckEvidence.tsx'
import { isTerminal, type AgentEvent, type Task, type ChangesSummary } from '../api.ts'
import { changeSummaries } from '../changes.ts'
import { ChangesCard } from './ChangesCard.tsx'
import { splitStudioViewContext } from '../plugins/studioContextText.ts'
import chatCss from '../dsh/chat/ChatView.module.css'
import actionsCss from '../dsh/chat/MessageIconActions.module.css'
import messageCss from '../dsh/chat/MessageItem.module.css'
import { markdownLabels } from '../dsh/markdown-labels.ts'
import { writeClipboard } from '../dsh/ui-primitives/clipboard.ts'
import { useCopyFeedback } from '../dsh/ui-primitives/use-copy-feedback.ts'
import { t } from '../i18n.ts'
import { awaitingModel, chatItems, classifyToolFailures, reviewImpact, flattenItems, formatDuration, intermediateProgressNotes, latestUserQuestion, liveToolTrail, splitTurnItems, type ChatItem, type TurnEndReason, type UserQuestion } from '../model.ts'
import { useTaskDuration } from '../useTaskDuration.ts'
import { AssistantMessage } from './AssistantMessage.tsx'
import type { OpenFilePreview } from '../filePreview.ts'
import { resolveFileLinkPaths } from '../fileLinkPaths.ts'
import { isChat } from '../sidebarModel.ts'
import { AttachmentCards } from './AttachmentCard.tsx'
import { ConversationTaskProvider } from './ConversationTask.tsx'
import css from './ChatView.module.css'
import { ProcessList, liveActivity, toolProgressLabel } from './ProcessList.tsx'
import { ToolRow } from './ToolRow.tsx'
import { NoteProposal } from './NoteProposal.tsx'
import { ApprovalCards } from './ApprovalCards.tsx'
import { RewindControl } from './RewindControl.tsx'
import { SmoothMarkdown } from './SmoothMarkdown.tsx'
import { hasUserMarkdownSyntax, preserveUserLineBreaks } from './userMarkdown.ts'

/** What the AI reviewer decided in "approve for me" mode. */
const REVIEW_LABELS: Record<string, string> = { allow: 'AI 审批 · 已允许', deny: 'AI 审批 · 已拒绝', ask: 'AI 审批 · 转交给你' }

/** Technical details stay available without interrupting the review. */
function TurnErrorMessage({ message }: { message: string }) {
  const [open, setOpen] = useState(false)
  return (
    <span className={messageCss.turnErrorMessage}>
      <span>本轮答复未完成，请核对已完成的工作并检查模型连接。</span>
      <button type="button" aria-expanded={open} className={messageCss.turnErrorToggle} onClick={() => { setOpen(value => !value) }}>
        {open ? '收起诊断' : '诊断详情'}
      </button>
      {open && <span>{message}</span>}
    </span>
  )
}

/** Copy action button for user messages, matching AssistantMessage's copy control. */
function UserCopyButton({ text }: { text: string }) {
  const { copied, onCopy } = useCopyFeedback(text)
  const label = copied ? t('markdown.copied') : t('markdown.copy')
  return (
    <Tooltip label={label}>
      <button type="button" className={actionsCss.action} aria-label={label} onClick={onCopy}>
        {copied ? <IconCheckOutlineRegular size={15} /> : <IconCopyOutlineRegular size={15} />}
      </button>
    </Tooltip>
  )
}

/** User message row with automatic Markdown rendering + Raw/MD toggle and raw copy. */
const UserTurnRow = memo(function UserTurnRow({
  item,
  skillTitles,
  turn,
  canRewind,
  taskId,
  slashNames,
  onFilePreview,
  onChangesUpdated,
}: {
  item: Extract<ChatItem, { kind: 'user' }>
  skillTitles: ReadonlyMap<string, string>
  turn: number
  canRewind: boolean
  taskId?: string | undefined
  slashNames: readonly string[]
  onFilePreview?: OpenFilePreview | undefined
  onChangesUpdated?: (() => void) | undefined
}) {
  const parsed = useMemo(() => splitStudioViewContext(item.text), [item.text])
  const isMarkdown = useMemo(() => hasUserMarkdownSyntax(parsed.body), [parsed.body])
  const [showRaw, setShowRaw] = useState(false)
  const labels = useMemo(() => markdownLabels(t), [])
  const renderedMarkdown = useMemo(
    () => (isMarkdown && !showRaw ? preserveUserLineBreaks(parsed.body) : ''),
    [isMarkdown, showRaw, parsed.body],
  )
  const hasText = parsed.body.trim() !== ''

  return (
    <div
      className={`${chatCss.flowItem} ${css.userWithRewind}`}
      data-chat-flow-kind="user"
      data-chat-turn-message={item.key}
      data-event-seq={item.key}
      data-turn={turn}
      tabIndex={-1}
    >
      <div className={messageCss.userRow}>
        <div className={messageCss.userStack}>
          {item.engineeringSkills?.length ? (
            <div className={css.sentSkills} aria-label="本轮已选技能">
              <span>已选 {item.engineeringSkills.length} 个技能</span>
              {item.engineeringSkills.map(id => {
                const progress = item.skillProgress?.[id]
                return <span key={id} data-status={progress?.status} title={progress?.reason || undefined}>
                  {skillTitles.get(id) ?? id}{progress && <small>{progress.status}</small>}
                </span>
              })}
            </div>
          ) : null}
          {item.attachments?.length ? <AttachmentCards items={item.attachments} onFilePreview={onFilePreview} /> : null}
          {parsed.context && (
            <details className={css.viewContextPill}>
              <summary className={css.viewContextSummary}>
                <span className={css.viewContextDot} aria-hidden="true" />
                <span className={css.viewContextLabel}>{parsed.context.label}</span>
                <span className={css.viewContextTag}>视图上下文</span>
              </summary>
              <pre className={css.viewContextBody}>{parsed.context.text}</pre>
            </details>
          )}
          {parsed.body && (
            isMarkdown && !showRaw ? (
              <div className={clsx(messageCss.bubble, css.userMarkdownBubble)}>
                <MarkdownText text={renderedMarkdown} labels={labels} />
              </div>
            ) : (
              <div className={messageCss.bubble}>
                {projectUserText(parsed.body, [], slashNames, 'skill', onFilePreview ? { openFile: onFilePreview } : undefined)}
              </div>
            )
          )}
        </div>
      </div>
      {(hasText || canRewind) && (
        <div className={clsx(actionsCss.actions, css.userActions)}>
          {hasText && <UserCopyButton text={parsed.body} />}
          {isMarkdown && (
            <Tooltip label={showRaw ? '切换为 Markdown 渲染' : '查看 Markdown 原文'}>
              <button
                type="button"
                className={css.userRawToggle}
                onClick={() => setShowRaw(v => !v)}
              >
                {showRaw ? 'MD' : '原文'}
              </button>
            </Tooltip>
          )}
          {canRewind && taskId && <RewindControl taskId={taskId} turn={turn} onRewound={() => onChangesUpdated?.()} />}
        </div>
      )}
    </div>
  )
})

function TurnEnd({ reason, durationMs }: { reason: TurnEndReason; durationMs?: number | undefined }) {
  const durationText = durationMs !== undefined ? formatDuration(durationMs) : ''
  if (reason.kind === 'completed') {
    return null
  }
  if (reason.kind === 'aborted') {
    return (
      <div className={css.turnNote}>
        {t('app.aborted')}
        {durationText && <span className={css.turnDurationSpan}> · 耗时 {durationText}</span>}
      </div>
    )
  }
  if (reason.kind === 'interrupted') {
    return (
      <div className={css.turnNote}>
        本轮已中断
        {durationText && <span className={css.turnDurationSpan}> · 耗时 {durationText}</span>}
      </div>
    )
  }
  return (
    <div className={messageCss.turnErrorRow} role="status">
      <StateDot state="error" className={messageCss.turnErrorDot} />
      <div className={messageCss.turnErrorCopy}>
        <span className={messageCss.turnErrorTitle}>
          {t('message.turnError')}
          {durationText && <span className={css.turnDurationSpan}> (耗时 {durationText})</span>}
        </span>
        <TurnErrorMessage message={[reason.code, reason.message].filter(Boolean).join(' · ')} />
      </div>
    </div>
  )
}

/** Lazy-rendered subagent card: avoids running `chatItems()` or mounting child DOM while collapsed. */
const DelegateCard = memo(function DelegateCard({
  item,
  slashNames,
  onOpenTask,
}: {
  item: Extract<ChatItem, { kind: 'subagent' }>
  slashNames: readonly string[]
  onOpenTask: (taskId: string) => void
}) {
  const [open, setOpen] = useState(false)
  const stepCount = useMemo(
    () => item.events.reduce((n, ev) => n + (ev.type === 'tool/call' ? 1 : 0), 0),
    [item.events],
  )
  const process = useMemo(() => (open ? chatItems(item.events) : []), [open, item.events])
  const hasReport = open && process.some(child => child.kind === 'assistant' && child.text === item.report)
  const statusLabel = item.review.startsWith('accepted') ? '主 Agent 已验收'
    : item.review.startsWith('needs_work') ? '需要补齐'
    : item.review.startsWith('unresolved') ? '存在未解决项'
    : item.status === 'running' ? '执行中'
    : item.status === 'done' || item.status === 'completed' ? '已完成' : `${item.status} · 待处理`
  const label = stepCount > 0 ? `${statusLabel} · ${stepCount} 步` : statusLabel
  return (
    <details
      className={css.delegateCard}
      data-agent-id={item.agentId}
      onToggle={e => setOpen((e.currentTarget as HTMLDetailsElement).open)}
    >
      <summary><strong>{item.name}</strong><span>{label}</span></summary>
      {open && (
        <>
          <div className={css.delegateProcess}>
            {process.map(child => (
              <Item key={child.key} item={child} turnClosed={item.status !== 'running'} slashNames={slashNames} onOpenTask={onOpenTask} />
            ))}
          </div>
          {item.report && !hasReport && <SmoothMarkdown text={item.report} labels={markdownLabels(t)} />}
          {item.review && <p className={css.turnNote}>{item.review}</p>}
        </>
      )}
    </details>
  )
})

function Item({
  item,
  turnClosed,
  slashNames,
  onOpenTask,
  onFilePreview,
}: {
  item: ChatItem
  onFilePreview?: OpenFilePreview | undefined
  turnClosed: boolean
  slashNames: readonly string[]
  onOpenTask: (taskId: string) => void
}) {
  switch (item.kind) {
    case 'turn':
      return null
    case 'user': {
      const parsed = splitStudioViewContext(item.text)
      return (
        <div className={messageCss.userRow}>
          <div className={messageCss.userStack}>
            {item.attachments?.length ? <AttachmentCards items={item.attachments} onFilePreview={onFilePreview} /> : null}
            {parsed.context && (
              <details className={css.viewContextPill}>
                <summary className={css.viewContextSummary}>
                  <span className={css.viewContextDot} aria-hidden="true" />
                  <span className={css.viewContextLabel}>{parsed.context.label}</span>
                  <span className={css.viewContextTag}>视图上下文</span>
                </summary>
                <pre className={css.viewContextBody}>{parsed.context.text}</pre>
              </details>
            )}
            {parsed.body && <div className={messageCss.bubble}>{projectUserText(parsed.body, [], slashNames, 'skill', onFilePreview ? { openFile: onFilePreview } : undefined)}</div>}
          </div>
        </div>
      )
    }
    case 'assistant':
      return <AssistantMessage text={item.text} reasoning={item.reasoning} streaming={item.streaming} />
    case 'subagent':
      return <DelegateCard item={item} slashNames={slashNames} onOpenTask={onOpenTask} />
    case 'retrospective':
      return <div className={css.observerAdvice}>
        <strong>Observer 复盘</strong>
        <SmoothMarkdown text={item.text} labels={markdownLabels(t)} />
      </div>
    case 'observer':
      return (
        <div className={css.observerAdvice}>
          <strong>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" style={{ flex: 'none', color: 'var(--codex-blue-primary, #007aff)' }}>
              <path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z" />
              <circle cx="12" cy="12" r="3" />
            </svg>
            Observer 建议
          </strong>
          {item.summary && <span>{item.summary}</span>}
          <ul>{item.suggestions.map((suggestion, index) => <li key={index}>{suggestion}</li>)}</ul>
        </div>
      )
    case 'interjection':
      return <div className={css.interjection}>
        <span className={css.interjectionTag}>{item.delivered ? '插话 · 已送达' : '插话 · 下一步送达'}</span>
        <span>{item.text}</span>
      </div>
    case 'tool':
      return (
        <>
          <ToolRow
            name={item.name}
            rawArguments={item.arguments}
            result={item.result}
            stopped={turnClosed}
            onOpenChild={onOpenTask}
            line={item.line}
          />
          {item.review && (
            <div className={css.interjection}>
              <span className={css.interjectionTag}>{REVIEW_LABELS[item.review.decision] ?? 'AI 审批'}</span>
              <span>{item.review.reason}</span>
            </div>
          )}
        </>
      )
    case 'call':
    case 'program':
      return <ProcessList items={[item]} closed={turnClosed} onOpenTask={onOpenTask}
        renderItem={child => <Item item={child} turnClosed={turnClosed} slashNames={slashNames} onOpenTask={onOpenTask} />} />
    case 'turn-end':
      return <TurnEnd reason={item.reason} durationMs={item.durationMs} />
  }
}

interface AssistantTurnData {
  turn: number
  key: string
  entries: ChatItem[]
  turnEnd?: (ChatItem & { kind: 'turn-end' }) | undefined
  closed: boolean
  durationMs?: number | undefined
}

function UserQuestionCard({ question, onAnswer }: {
  question: UserQuestion
  onAnswer: ((label: string) => void) | undefined
}) {
  return (
    <section className={css.questionCard} aria-label="请你决定">
      <div className={css.questionEyebrow}>请你决定</div>
      <p className={css.questionTitle}>{question.question}</p>
      <div className={css.questionOptions}>
        {question.options.map(option => (
          <button className={css.questionOption} type="button" key={option.label}
            disabled={!onAnswer} onClick={() => onAnswer?.(option.label)}>
            <span className={css.questionOptionText}>
              <span className={css.questionOptionTitle}>
                <strong>{option.label}</strong>
                {option.recommended && <span className={css.questionBadge}>推荐</span>}
              </span>
              {option.description && <span className={css.questionDescription}>{option.description}</span>}
            </span>
            <IconChevronRightOutlineRegular size={16} />
          </button>
        ))}
      </div>
    </section>
  )
}

function AssistantTurnContent({
  turn,
  latestTurn,
  taskId,
  changes,
  trackingError,
  showChanges,
  onChangesUpdated,
  onFilePreview,
  running,
  dockActivity,
  liveDurationMs,
  slashNames,
  onOpenTask,
  workspace,
  questionKey,
  answerQuestion,
}: {
  turn: AssistantTurnData
  latestTurn: number
  taskId: string
  changes: ChangesSummary | undefined
  trackingError: string | undefined
  showChanges: boolean
  onFilePreview?: OpenFilePreview | undefined
  onChangesUpdated: (() => void) | undefined
  running: boolean
  dockActivity: boolean
  liveDurationMs?: number | undefined
  slashNames: readonly string[]
  onOpenTask: (taskId: string) => void
  workspace: string | null | undefined
  questionKey: string | undefined
  answerQuestion: ((label: string) => void) | undefined
}) {
  const isTurnRunning = !turn.closed && running
  const [userToggled, setUserToggled] = useState<boolean | null>(null)
  const open = userToggled ?? false

  const labels = useMemo(() => markdownLabels(t), [])


  // Note proposals wait for the user, so they sit below the answer, not in the collapsible process.
  const isNote = (item: ChatItem): item is ChatItem & { kind: 'tool' } => item.kind === 'tool' && item.name === 'propose_project_note'
  const notes = turn.entries.filter(isNote)
  const { process, conclusion } = splitTurnItems(turn.entries.filter(item => !isNote(item)))
  const hasReasoning = Boolean(conclusion?.reasoning && conclusion.reasoning.trim() !== '')
  const duration = turn.durationMs ?? (isTurnRunning ? liveDurationMs : undefined)
  const toolCount = useMemo(() => flattenItems(process).filter(item => item.kind === 'tool').length, [process])
  const trail = useMemo(() => (isTurnRunning ? liveToolTrail(process, 4) : []), [isTurnRunning, process])
  const progressNotes = useMemo(() => intermediateProgressNotes(process), [process])
  const failureSummary = useMemo(() => (turn.closed ? classifyToolFailures(turn.entries) : null), [turn.closed, turn.entries])
  const [diagExpanded, setDiagExpanded] = useState(false)
  const historical = latestTurn > turn.turn
  const discoveryOnly = turn.turnEnd?.reason.kind === 'completed' && failureSummary?.hardFailed.every(
    failure => failure.name === 'read_tool_contracts' || failure.name === 'find_library_methods')
  const diagnosticOnly = historical || discoveryOnly

  const headerLabel = useMemo(() => {
    const toolSuffix = toolCount > 0 ? ` · ${toolCount} 次工具` : ''
    if (isTurnRunning) {
      return duration !== undefined
        ? `思考与执行中 · 已用时 ${formatDuration(duration)}${toolSuffix}`
        : `思考与执行中…${toolSuffix}`
    }
    if (duration !== undefined) {
      return `用时 ${formatDuration(duration)}${toolSuffix}`
    }
    return `执行过程${toolSuffix}`
  }, [duration, isTurnRunning, toolCount])

  const conclusionText = conclusion?.text ?? ''

  return (
    <div className={css.assistantTurnRoot}>
      {/* 1. Collapsible Process Header: e.g. "用时 6分钟 58秒 >" */}
      <div className={css.processHeaderRow}>
        <button
          type="button"
          className={css.processHeaderBtn}
          onClick={() => setUserToggled(!open)}
          aria-expanded={open}
          title={open ? '收起执行过程与思考' : '展开执行过程与思考'}
        >
          <span>{headerLabel}</span>
          <span className={css.chevronIcon}>
            {open ? (
              <IconChevronDownOutlineRegular size={13} />
            ) : (
              <IconChevronRightOutlineRegular size={13} />
            )}
          </span>
        </button>
      </div>

      {/* 2. Expanded Process Container (Thinking + Tools) - Borderless like Figure 2 */}
      {open && (
        <div className={css.processContainer}>
          {process.length > 0 && (
            <div className={css.toolsList}>
              <ProcessList items={process} closed={turn.closed} onOpenTask={onOpenTask}
                renderItem={item => <Item item={item} turnClosed={turn.closed} slashNames={slashNames} onOpenTask={onOpenTask} />} />
            </div>
          )}

          {hasReasoning && conclusion && (
            <div className={css.reasoningText}>
              <SmoothMarkdown text={conclusion.reasoning} labels={labels} streaming={conclusion.streaming} variant="compact" />
            </div>
          )}

          {!hasReasoning && process.length === 0 && notes.length === 0 && (
            <div style={{ color: 'var(--dsw-alias-label-tertiary, #9ca3af)', fontSize: 12, padding: '4px 0' }}>
              （本轮未产生额外的思考或外部工具调用）
            </div>
          )}
        </div>
      )}

      {/* 2b. Intermediate Assistant Progress kept visible when process drawer is collapsed (desktop-iced parity) */}
      {!open && progressNotes.length > 0 && (
        <div className={css.intermediateTrail}>
          {progressNotes.slice(-2).map(note => (
            <div key={note.key} className={css.intermediateItem}>
              <SmoothMarkdown text={note.text} labels={labels} variant="compact" />
            </div>
          ))}
        </div>
      )}

      {/* 3. Conclusion (Final Answer Text) */}
      {conclusion?.userQuestion ? (
        <div className={css.conclusionBody} data-event-seq={conclusion.key}>
          <UserQuestionCard question={conclusion.userQuestion}
            onAnswer={conclusion.key === questionKey ? answerQuestion : undefined} />
        </div>
      ) : conclusionText !== '' && (
        <div className={css.conclusionBody} data-event-seq={conclusion?.key}>
          <AssistantMessage text={conclusionText} reasoning="" streaming={conclusion?.streaming} />
        </div>
      )}

      {isTurnRunning && trail.length > 0 && (
        <div className={css.liveTrail} aria-label="实时执行轨迹">
          {trail.map(step => (
            <span key={step.key} className={css.liveTrailChip} data-state={step.state}>
              <span className={css.liveTrailDot} aria-hidden="true" />
              <span>{step.name}</span>
            </span>
          ))}
        </div>
      )}

      {isTurnRunning && conclusion?.streaming && !!conclusion.toolProgress?.length && (
        <div className={css.inFlightAnalyzing} role="status">{toolProgressLabel(conclusion)}</div>
      )}

      {turn.closed && failureSummary && (
        <>
          {failureSummary.gateBlocked.length > 0 && (
            <div className={css.gateNotice} role="status">
              <span className={css.gateNoticeBadge}>待确认</span>
              <div className={css.gateNoticeText}>
                有 {failureSummary.gateBlocked.length} 项需要人工核定，请核对依据并补齐资料后继续。
                <details><summary>诊断详情</summary>{failureSummary.gateBlocked.map(f => f.name + ' · ' + f.reason).join('；')}</details>
              </div>
            </div>
          )}
          {failureSummary.hardFailed.length > 0 && (
            <div className={diagnosticOnly ? css.pastFault : css.faultNotice} role={diagnosticOnly ? 'group' : 'alert'}>
              <div className={css.faultNoticeTop}>
                <span className={css.faultNoticeBadge}>{historical ? '历史诊断' : discoveryOnly ? '过程记录' : '待处理'}</span>
                <span className={css.faultNoticeText}>
                  {discoveryOnly ? `第 ${turn.turn} 轮已完成，工具查询有异常` : historical ? `第 ${turn.turn} 轮有工具执行失败` : [...new Set(failureSummary.hardFailed.map(reviewImpact))].join(' ')}
                </span>
                {historical && <button type="button" className={css.faultToggleBtn} onClick={event => {
                  const scope = event.currentTarget.closest('[data-conversation-scroll]') ?? event.currentTarget.closest('main')
                  scope?.querySelector(`[data-chat-flow-kind="assistant"][data-turn="${latestTurn}"]`)?.scrollIntoView({block:'start'})
                }}>{running ? '查看当前进度' : '查看最新答复'}</button>}
                <button type="button" className={css.faultToggleBtn} aria-expanded={diagExpanded} onClick={() => setDiagExpanded(v => !v)}>
                  {diagExpanded ? '收起诊断' : '诊断详情'}
                </button>
              </div>
              {!historical && !running && failureSummary.hardFailed.map(f => f.retryArgs
                ? <RecheckEvidence key={taskId + ':' + turn.turn + ':' + f.retryArgs} raw={f.retryArgs} /> : null)}
              {diagExpanded && (
                <ul className={css.faultDetailList}>
                  {failureSummary.hardFailed.map((f, index) => (
                    <li key={index}><code>{f.name}</code>：{f.reason || '未返回详细错误文本'}</li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </>
      )}

      {/* 4. In-flight Indicator when concluding text hasn't arrived yet (Figure 2) */}
      {!dockActivity && isTurnRunning && conclusionText === '' && (
        <div className={css.inFlightAnalyzing}>
          <TextShimmer active className={css.thinking}>
            {liveActivity(process) || '正在分析请求'}
          </TextShimmer>
        </div>
      )}

      {notes.map(note => <NoteProposal key={note.key} callId={note.callId} rawArguments={note.arguments} workspace={workspace} />)}

      {showChanges && changes && <ChangesCard taskId={taskId} summary={changes} running={running} onChangesUpdated={onChangesUpdated} onFilePreview={onFilePreview} />}
      {showChanges && trackingError && <details className={css.turnNote}><summary>部分改动未能记录，请核对文件版本 · 诊断详情</summary>{trackingError}</details>}
      {showChanges && !changes && flattenItems(turn.entries).some(item => item.kind === 'tool' && /^(write_file|replace_range|edit_file)$/.test(item.name) && item.result && !item.result.isError) && <p className={css.turnNote}>这轮没有可用的修改前后快照，无法显示准确统计或撤销。</p>}
      {/* 7. Error or Abort notices if any */}
      {turn.turnEnd && (
        <TurnEnd reason={turn.turnEnd.reason} durationMs={turn.durationMs} />
      )}
    </div>
  )
}

type ChatNode =
  | { kind: 'subagent'; item: ChatItem & { kind: 'subagent' } }
  | { kind: 'user'; item: ChatItem & { kind: 'user' }; turn: number }
  | { kind: 'retrospective'; item: ChatItem & { kind: 'retrospective' } }
  | { kind: 'assistant-turn'; turn: AssistantTurnData }
  | { kind: 'turn-end'; item: ChatItem & { kind: 'turn-end' } }

/** Transcript column using ui-chat's ChatView frame, column width, and flow gap; the conversation scroll body scrolls it. */
const AssistantTurnView = memo(AssistantTurnContent)

export function ChatView({ history, dockActivity = false, events, projectedItems, task, running, onOpenTask, onChangesUpdated, onRevealRightPanel, onFilePreview, onAnswerQuestion }: {
  history?: HistoryPager | undefined
  dockActivity?: boolean
  events: readonly AgentEvent[]
  projectedItems?: readonly ChatItem[]
  task?: Task | undefined
  running: boolean
  onOpenTask: (taskId: string) => void
  onChangesUpdated?: (() => void) | undefined
  /** Reveal the right inspector panel; a summary file link opens it before naming the path. */
  onRevealRightPanel?: (() => void) | undefined
  onFilePreview?: OpenFilePreview | undefined
  onAnswerQuestion?: ((label: string) => Promise<boolean>) | undefined
}) {
  const api = useAgentApi()
  const [slashNames, setSlashNames] = useState<readonly string[]>([])
  const [skillTitles, setSkillTitles] = useState<ReadonlyMap<string, string>>(() => new Map())
  useEffect(() => {
    api.commands().then(
      (body) => {
        setSlashNames(body.commands.map(command => command.name))
        setSkillTitles(new Map((body.engineering ?? []).map(skill => [skill.id, skill.title])))
      },
      () => {},
    )
  }, [api])

  // A settled summary links its files. With no in-app file viewer, the click
  // still has to answer: reveal the inspector panel and put `path:line` where
  // the user can paste it, then say so instead of leaving a dead-looking link.
  const [fileNotice, setFileNotice] = useState<{ readonly seq: number; readonly text: string; readonly success: boolean }>()
  const noticeSeq = useRef(0)
  const openFile = useCallback((path: string, options?: { line?: number }) => {
    if (onFilePreview) { onFilePreview(path, options); return }
    const target = options?.line === undefined ? path : `${path}:${String(options.line)}`
    onRevealRightPanel?.()
    void writeClipboard(target).then((copied) => {
      noticeSeq.current += 1
      setFileNotice({
        seq: noticeSeq.current,
        text: copied ? `已复制路径 ${target}` : `路径 ${target}`,
        success: copied,
      })
    })
  }, [onFilePreview, onRevealRightPanel])
  const items = useMemo(() => projectedItems ?? chatItems(events, task), [projectedItems, events, task])
  const questionKey = latestUserQuestion(items)
  const questionIdentity = questionKey && task ? `${task.task_id}:${questionKey}` : undefined
  const [submittedQuestion, setSubmittedQuestion] = useState<string>()
  const answerLock = useRef<string>()
  const answerQuestion = !running && task?.status === 'completed' && questionIdentity && onAnswerQuestion
    && submittedQuestion !== questionIdentity
    ? async (label: string) => {
      if (answerLock.current === questionIdentity) return
      answerLock.current = questionIdentity
      setSubmittedQuestion(questionIdentity)
      let sent = false
      try { sent = await onAnswerQuestion(label) }
      finally {
        if (!sent && answerLock.current === questionIdentity) {
          answerLock.current = undefined
          setSubmittedQuestion(undefined)
        }
      }
    }
    : undefined
  const changes = useMemo(() => changeSummaries(events), [events])
  const latestTurn = useMemo(() => {
    const event = events.findLast(e => (e.type === 'turn/start' || e.type === 'turn/end') && typeof e.data.turn === 'number')
    return Number(event?.data.turn ?? 0)
  }, [events])
  const trackingErrors = useMemo(() => {
    const map = new Map<number, string>()
    for (const event of events) if (event.type === 'workspace/changes_error') map.set(Number(event.data.turn), String(event.data.message))
    return map
  }, [events])
  const durationInfo = useTaskDuration(events, task, running)
  const thinking = running && awaitingModel(events)
  const acceptanceEvent = events.findLast(event => ['turn/start', 'observer/retrospective_start', 'observer/retrospective', 'observer/followup'].includes(event.type))
  const acceptancePhase = running && acceptanceEvent?.type === 'observer/retrospective_start' ? 'Observer 正在验收本轮结果…'
    : running && acceptanceEvent?.type === 'observer/followup' ? '正在补齐 Observer 指出的具体缺口…' : undefined

  const closedBefore = useMemo(() => {
    let lastEnd = -1
    items.forEach((item, index) => { if (item.kind === 'turn-end') lastEnd = index })
    return lastEnd
  }, [items])

  const closedTurns = useRef(new Map<string, AssistantTurnData>())
  const nodes = useMemo<ChatNode[]>(() => {
    const list: ChatNode[] = []
    let currentTurn: AssistantTurnData | null = null
    let turnNumber = 1

    const flushTurn = () => {
      if (currentTurn) {
        if (
          currentTurn.entries.length > 0 ||
          !currentTurn.closed
        ) {
          const prior = closedTurns.current.get(currentTurn.key)
          const reuse = currentTurn.closed && prior && prior.turnEnd === currentTurn.turnEnd
            && prior.turn === currentTurn.turn && prior.entries.length === currentTurn.entries.length
            && currentTurn.entries.every((item, i) => item === prior.entries[i])
          list.push({ kind: 'assistant-turn', turn: reuse ? prior : currentTurn })
        } else if (currentTurn.turnEnd) {
          list.push({ kind: 'turn-end', item: currentTurn.turnEnd })
        }
        currentTurn = null
      }
    }

    items.forEach((item, index) => {
      if (item.kind === 'turn') {
        flushTurn()
        turnNumber = item.turn
        return
      }

      if (item.kind === 'user') {
        flushTurn()
        list.push({ kind: 'user', item, turn: turnNumber })
        return
      }

      if (item.kind === 'subagent') {
        flushTurn()
        list.push({ kind: 'subagent', item })
        return
      }

      if (item.kind === 'retrospective') {
        flushTurn()
        list.push({ kind: 'retrospective', item })
        return
      }

      if (item.kind === 'tool' || item.kind === 'call' || item.kind === 'program' || item.kind === 'observer' || item.kind === 'interjection') {
        if (!currentTurn) {
          currentTurn = {
            key: `turn:${item.key}`,
            turn: turnNumber,
            entries: [],
            closed: index < closedBefore || (!running && (item.kind === 'tool' || item.kind === 'call' || item.kind === 'program')),
          }
        }
        currentTurn.entries.push(item)
        return
      }

      if (item.kind === 'assistant') {
        if (!currentTurn) {
          currentTurn = {
            key: `turn:${item.key}`,
            turn: turnNumber,
            entries: [],
            closed: index < closedBefore,
          }
        }
        currentTurn.entries.push(item)
        return
      }

      if (item.kind === 'turn-end') {
        if (currentTurn) {
          currentTurn.turnEnd = item
          currentTurn.closed = true
          currentTurn.durationMs = item.durationMs
          flushTurn()
        } else {
          list.push({ kind: 'turn-end', item })
        }
        return
      }
    })

    flushTurn()
    return list
  }, [items, closedBefore, running])

  useEffect(() => {
    const cache = new Map<string, AssistantTurnData>()
    for (const n of nodes) if (n.kind === 'assistant-turn' && n.turn.closed) cache.set(n.turn.key, n.turn)
    closedTurns.current = cache
  }, [nodes])

  const frame = (
    // The transcript names the conversation it renders: a jump that arrives while
    // the previous chat is still on screen must not scroll the wrong rows.
    <div className={chatCss.frame} data-chat-task={task?.task_id ?? ''}>
      <div className={chatCss.root}>
        <div className={chatCss.scroll} data-chat-scroll>
          <div className={chatCss.column}>
            {acceptancePhase && <div className={chatCss.hint} role="status">{acceptancePhase}</div>}
            {items.length === 0 && !thinking && (running || task?.status !== 'draft') && <div className={chatCss.hint}>{t('app.waiting')}</div>}

            <HistoryStart key={task?.task_id} history={history} first={events[0]?.seq}>
            {nodes.map((node, index) => {
              const key = node.kind === 'assistant-turn' ? node.turn.key : node.item.key
              const turn = node.kind === 'assistant-turn' ? node.turn.turn : node.kind === 'user' ? node.turn : undefined
              const renderRow = () => {
              if (node.kind === 'user') {
                const canRewind = Boolean(task && !running && task.parent_task_id === null)
                return (
                  <UserTurnRow
                    key={node.item.key}
                    item={node.item}
                    skillTitles={skillTitles}
                    turn={node.turn}
                    canRewind={canRewind}
                    taskId={task?.task_id}
                    slashNames={slashNames}
                    onFilePreview={onFilePreview}
                    onChangesUpdated={onChangesUpdated}
                  />
                )
              }

              if (node.kind === 'assistant-turn') {
                return (
                  <div key={node.turn.key} className={chatCss.flowItem} data-chat-flow-kind="assistant" data-turn={node.turn.turn}>
                    <AssistantTurnView
                      turn={node.turn}
                      latestTurn={latestTurn}
                      taskId={task?.task_id ?? ''}
                      changes={changes.get(node.turn.turn)}
                      trackingError={trackingErrors.get(node.turn.turn)}
                      showChanges={!running && !!task && isTerminal(task.status)}
                      onChangesUpdated={onChangesUpdated}
                      onFilePreview={onFilePreview}
                      running={running}
                      dockActivity={dockActivity}
                      liveDurationMs={node.turn.closed ? undefined : durationInfo.currentTurnDurationMs}
                      slashNames={slashNames}
                      onOpenTask={onOpenTask}
                      workspace={task?.workspace}
                    questionKey={questionKey}
                    answerQuestion={answerQuestion}
                    />
                  </div>
                )
              }

              return (
                <div key={node.item.key} className={chatCss.flowItem} data-chat-flow-kind={node.item.kind} data-event-seq={node.item.key}>
                  <Item
                    item={node.item}
                    turnClosed={true}
                    slashNames={slashNames}
                    onOpenTask={onOpenTask}
                  />
                </div>
              )
              }
              return <HistoryRow key={key} eventKey={key} turn={turn} pinned={index >= nodes.length-4 || node.kind === 'subagent'}>
                {renderRow()}
              </HistoryRow>
            })}
            </HistoryStart>

            {task && <ApprovalCards className={chatCss.flowItem} taskId={task.task_id} events={events} />}

            {!dockActivity && running && (() => {
              const lastNode = nodes.at(-1)
              const hasOpenAssistantTurn = lastNode?.kind === 'assistant-turn' && !lastNode.turn.closed
              return !hasOpenAssistantTurn && (thinking || nodes.length === 0 || lastNode?.kind === 'user')
            })() && (
              <div className={chatCss.flowItem}>
                <TextShimmer active className={css.thinking}>
                  {durationInfo.currentTurnDurationMs !== undefined
                    ? `${t('message.stepProcess.thinking')} · 已用时 ${formatDuration(durationInfo.currentTurnDurationMs)}`
                    : t('message.stepProcess.thinking')}
                </TextShimmer>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  )
  const resolveFilePaths = useCallback((path: string) => {
    return resolveFileLinkPaths(path, {
      workspaceRoot: task?.workspace ?? undefined,
      isChatSession: task ? isChat(task) : true,
    })
  }, [task])
  // Rows name this conversation's saved pictures without a prop chain; the file
  // delegate reaches every settled link inside this transcript.
  return (
    <ConversationTaskProvider taskId={task?.task_id ?? ''}>
      <MarkdownDelegateProvider openFile={openFile} resolveFilePaths={resolveFilePaths}>{frame}</MarkdownDelegateProvider>
      {fileNotice !== undefined && (
        <Toast
          key={fileNotice.seq}
          text={fileNotice.text}
          {...(fileNotice.success ? { tone: 'success' as const } : {})}
          onDone={() => { setFileNotice(undefined) }}
        />
      )}
    </ConversationTaskProvider>
  )
}
