import { lazy, Suspense, memo, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ConversationPage, HeroPage, SkillPackagesPage, type Tab } from './components/AgentPage.tsx'
const PluginPageHost = lazy(() => import('./components/PluginPageHost.tsx').then(m => ({ default: m.PluginPageHost })))
import { BLUEPRINT_OBSERVER_ENABLED } from './experimental/blueprintObserver/index.ts'
const BlueprintObserverHost = lazy(() => import('./experimental/blueprintObserver/BlueprintObserverHost.tsx').then(m => ({default: m.BlueprintObserverHost})))
import type { StudioAskAiRequest, StudioViewContext } from './plugins/protocol.ts'
import { BlueprintContext } from './builtin_plugins/blueprint/api.ts'
import type { BlueprintAgentCommand } from './builtin_plugins/blueprint/BlueprintAgentDock.tsx'
const BlueprintAgentDock = lazy(() => import('./builtin_plugins/blueprint/BlueprintAgentDock.tsx').then(m => ({ default: m.BlueprintAgentDock })))
import { buildDistillPlaybookPrompt } from './builtin_plugins/blueprint/playbookPrompts.ts'
import type { Task } from './api.ts'
const CodeChatDock = lazy(() => import('./components/CodeChatDock.tsx').then(m => ({ default: m.CodeChatDock })))
import { type AiFocus, type RemoteTool, remoteTools, SshContext } from './builtin_plugins/ssh/api.ts'
import { announceDraftReady } from './builtin_plugins/daily-report/api.ts'
import { CodexDock } from './components/CodexDock.tsx'
import { ParchmentQuillIcon } from './components/ParchmentQuillIcon.tsx'
import { ReviewProvider } from './components/ReviewDesk.tsx'
const CodexRightPanel = lazy(() => import('./components/CodexRightPanel.tsx').then(m => ({ default: m.CodexRightPanel })))
const ProjectArchive = lazy(() => import('./components/ProjectArchive.tsx').then(m => ({ default: m.ProjectArchive })))
import { ShellSetupDialog } from './components/ShellSetupDialog.tsx'
import { AppDialogHost } from './components/AppDialog.tsx'
import { startHorizontalResize } from './components/dragResize.ts'
import { isCodeShellContext } from './shellSetup.ts'
import { Sidebar } from './components/Sidebar.tsx'
import { toggleTheme } from './theme.ts'
import { usePluginPagesSnapshot } from './host/runtime.tsx'
import { previewFile, previewModule, type OpenFilePreview, type PendingOpen, type PreviewFile } from './filePreview.ts'
import { useAgentWorkspace } from './useAgentWorkspace.ts'
import css from './App.module.css'

const limitPanelWidth = (width: number) => Math.min(Math.floor(window.innerWidth * 0.65), 1100, Math.max(300, width))
const previewWidth = (viewport: number, preferred: number) =>
  viewport < 860 ? viewport : Math.round(Math.min(viewport - 446, Math.max(380, preferred || viewport * 0.62)))
type PreviewTabs = { taskId: string; files: PreviewFile[]; active: string | undefined }

/** Keep hidden views mounted (preserving PTY/WebSocket & scroll) without re-rendering during background streaming. */
const HiddenFreeze = memo(
  ({ children }: { hidden: boolean; children: ReactNode }) => <>{children}</>,
  (prev, next) => prev.hidden && next.hidden,
)

const SkillWorkbench = lazy(() => import('./components/SkillWorkbench.tsx').then(m => ({default: m.SkillWorkbench})))
const OfficeStudioView = lazy(() => import('./components/OfficeStudioView.tsx').then(m => ({default: m.OfficeStudioView})))
const SettingsModal = lazy(() => import('./components/SettingsModal.tsx').then(m => ({default: m.SettingsModal})))
const WorkspaceModal = lazy(() => import('./components/WorkspaceModal.tsx').then(m => ({default: m.WorkspaceModal})))
/** Assemble the task model and the Codex 4-column layout + SettingsModal overlay. */
export function App() {
  const workspace = useAgentWorkspace()
  const { packages: pluginPackages } = usePluginPagesSnapshot()
  const [tab, setTab] = useState<Tab>('chat')
  const [workbench, setWorkbench] = useState(false)
  const [workbenchMode, setWorkbenchMode] = useState<'flows' | 'blueprint'>('flows')
  const [git, setGit] = useState(false)
  const [blueprintWorkspace, setBlueprintWorkspace] = useState('')
  const [blueprintCommand, setBlueprintCommand] = useState<BlueprintAgentCommand>()
  const [blueprintRefreshSeq, setBlueprintRefreshSeq] = useState(0)
  const blueprintCommandSeq = useRef(0)
  const sendBlueprintCommand = useCallback((prompt: string) => {
    setBlueprintCommand({ id: ++blueprintCommandSeq.current, prompt })
  }, [])
  const selectBlueprintWorkspace = useCallback((path: string) => {
    setBlueprintWorkspace(path)
  }, [])
  const distillTaskToBlueprint = useCallback((task: Task) => {
    const targetWorkspace = task.workspace || workspace.activeWorkspace || workspace.info?.workspace || ''
    if (targetWorkspace) setBlueprintWorkspace(targetWorkspace)
    setOffice(false); setSsh(false); setGit(false); setWorkbench(true); setWorkbenchMode('blueprint')
    sendBlueprintCommand(buildDistillPlaybookPrompt([task]))
  }, [workspace.activeWorkspace, workspace.info?.workspace, sendBlueprintCommand])
  const [ssh, setSsh] = useState(false)
  const [sshMounted, setSshMounted] = useState(false)
  const [followAi, setFollowAi] = useState(() => {
    try { return localStorage.getItem('ssh_follow_ai') !== 'false' } catch { return true }
  })
  const [aiFocus, setAiFocus] = useState<AiFocus>()
  const [sshChatOpenSignal, setSshChatOpenSignal] = useState(0)
  const sshObservation = useRef<{ taskId: string; seq: number; turn: string; calls: Set<string> }>()
  // Auto-jump to SSH workbench only once when a session first connects to a server
  // during this app lifecycle; subsequent commands on that active connection update
  // aiFocus silently without stealing focus from Home.
  const sshAutoOpenedRef = useRef<Set<string>>(new Set())
  const [sshDraft, setSshDraft] = useState<{ text: string }>()
  const [sshViewContext, setSshViewContext] = useState<StudioViewContext | null>(null)
  // A prepared daily-report draft brings its page forward, the way an SSH
  // command opens the remote terminal.
  const [dailyReportPage, setDailyReportPage] = useState<{ owner: string; seq: number }>()
  const dailyReportWatch = useRef<{ taskId: string; seq: number } | null>(null)
  const [office, setOffice] = useState(false)
  const [officeMounted, setOfficeMounted] = useState(false)
  const [officeResetSignal, setOfficeResetSignal] = useState(0)
  const [officeViewContext, setOfficeViewContext] = useState<StudioViewContext | null>(null)
  const [officeDraft, setOfficeDraft] = useState<{ text: string; kind: 'prompt' }>()
  const [officeChatOpenSignal, setOfficeChatOpenSignal] = useState(0)
  const handleOfficeAskAi = useCallback((req: StudioAskAiRequest) => {
    if (req.prompt && req.prompt.trim()) setOfficeDraft({ text: req.prompt, kind: 'prompt' })
    setOfficeChatOpenSignal(value => value + 1)
  }, [])
  const [dark, setDark] = useState(() => document.body.hasAttribute('data-ds-dark-theme'))
  const [sidebarCollapsed, setSidebarCollapsed] = useState(() => window.innerWidth < 860)
  const [sidebarWidth, setSidebarWidth] = useState(() => {
    const saved = localStorage.getItem('codex_sidebar_width')
    return saved ? Number(saved) : 276
  })
  const [rightPanelOpen, setRightPanelOpen] = useState(false)
  const [viewport, setViewport] = useState(() => window.innerWidth)
  const compact = viewport < 860
  useEffect(() => {
    setSidebarCollapsed(compact)
  }, [compact])
  const [preferredPreview, setPreferredPreview] = useState(() => {
    try { return Number(localStorage.getItem('codex_document_width')) || 0 } catch { return 0 }
  })
  const [reading, setReading] = useState(false)
  const [rightPanelWidth, setRightPanelWidth] = useState(() => {
    const saved = localStorage.getItem('codex_right_panel_width')
    return limitPanelWidth((saved && Number(saved)) || 380)
  })
  const [newChatVersion, setNewChatVersion] = useState(0)
  const [mode, setMode] = useState<'preview' | 'changes' | 'archive'>('changes')
  const [preview, setPreview] = useState<PreviewTabs>()
  const [pendingOpen, setPendingOpen] = useState<PendingOpen>()
  const taskId = workspace.taskId
  useEffect(() => {
    if (sshObservation.current?.taskId !== taskId) sshObservation.current = undefined
    if (!taskId || workspace.session.task?.task_id !== taskId) return
    const events = workspace.session.events
    if (!sshObservation.current) {
      const launch = workspace.newTaskLaunch.current
      const locallyLaunched = launch?.taskId === taskId
      // Ignore the first history snapshot, except events from a prompt we just submitted.
      const baseline = locallyLaunched ? events.filter(event => event.time < launch.at).at(-1) : events.at(-1)
      sshObservation.current = { taskId, seq: baseline?.seq ?? -1, turn: '', calls: new Set() }
      if (locallyLaunched) workspace.newTaskLaunch.current = undefined
    }
    const observation = sshObservation.current
    let latest: AiFocus | undefined
    let open = false
    for (const event of events) {
      const { data } = event
      if (event.type === 'turn/start' || event.type === 'user/message') observation.turn = String(data.turn ?? event.seq)
      if (event.seq <= observation.seq || event.type !== 'tool/call') continue
      const tool = data.name as RemoteTool
      if (!remoteTools.includes(tool)) continue
      const turn = String(data.turn ?? observation.turn)
      const callId = turn + ':' + String(data.callId ?? data.call_id ?? event.seq)
      if (observation.calls.has(callId)) continue
      observation.calls.add(callId)
      if (!followAi) continue
      let args: Record<string, unknown>
      try {
        const value: unknown = typeof data.arguments === 'string' ? JSON.parse(data.arguments) : data.arguments ?? data.args
        if (!value || typeof value !== 'object' || Array.isArray(value)) continue
        args = value as Record<string, unknown>
      } catch { continue }
      if (typeof args.server_id !== 'string' || !args.server_id.trim()) continue
      const serverId = args.server_id.trim()
      const remotePath = [args.cwd, args.path, args.remote_path].find((value): value is string => typeof value === 'string' && !!value.trim())?.trim()
      latest = { seq: event.seq, taskId, serverId, tool, ...(remotePath ? { remotePath } : {}) }
      const connectionKey = `${taskId}:${serverId}`
      if (!sshAutoOpenedRef.current.has(connectionKey)) {
        sshAutoOpenedRef.current.add(connectionKey)
        open = true
      }
    }
    observation.seq = Math.max(observation.seq, events.at(-1)?.seq ?? -1)
    if (latest) setAiFocus(latest)
    if (open) {
      setSsh(true); setSshMounted(true); setOffice(false); setGit(false); setWorkbench(false)
      setSshChatOpenSignal(value => value + 1)
    }
  }, [taskId, workspace.session.task, workspace.session.events, workspace.newTaskLaunch, followAi])
  // A draft prepared during this session brings its own page forward. The
  // baseline is the session's high-water mark, so reopening a conversation that
  // already carried a draft does not move the user anywhere.
  useEffect(() => {
    const session = workspace.session
    // Wait for the history to load, otherwise every replayed event looks new.
    if (!taskId || session.task?.task_id !== taskId) return
    const events = session.events
    const last = events.at(-1)?.seq ?? -1
    const baseline = dailyReportWatch.current
    if (!baseline || baseline.taskId !== taskId) {
      dailyReportWatch.current = { taskId, seq: last }
      return
    }
    const ready = events.filter(event => event.type === 'daily_report/draft_ready' && event.seq > baseline.seq).at(-1)
    if (last > baseline.seq) dailyReportWatch.current = { taskId, seq: last }
    if (!ready) return
    setSsh(false); setGit(false); setOffice(false); setWorkbench(true); setWorkbenchMode('flows')
    setDailyReportPage({ owner: 'daily-report', seq: ready.seq })
    announceDraftReady()
  }, [taskId, workspace.session])
  const [archiveDraft, setArchiveDraft] = useState<{ id: string; root: string }>()
  useEffect(() => { setArchiveDraft(undefined) }, [workspace.activeWorkspace, workspace.sidebarMode, taskId])
  const panelTask = taskId ?? (archiveDraft?.root === workspace.activeWorkspace && workspace.sidebarMode === 'code' ? archiveDraft.id : undefined)
  const taskRoot = workspace.task?.workspace ?? workspace.activeWorkspace ?? ''
  const tabs = preview?.taskId === panelTask ? preview : undefined
  const openArchive = async () => {
    const id = await workspace.prepareArchive()
    if (!id) return
    setArchiveDraft({ id, root: workspace.activeWorkspace })
    setPreview(current => current?.taskId === id ? current : { taskId: id, files: [], active: undefined })
    setMode('archive')
    setRightPanelOpen(true)
    setRightPanelWidth(width => limitPanelWidth(Math.max(480, width)))
  }
  const openPreview = useCallback<OpenFilePreview>((path, options) => {
    const taskId = panelTask
    if (!taskId) return
    const file = previewFile(taskId, path, options, taskRoot)
    if (!file) return
    setPreview(current => {
      const files = current?.taskId === taskId ? current.files : []
      return { taskId, active: file.url, files: files.some(item => item.url === file.url)
        ? files.map(item => item.url === file.url ? file : item) : [...files, file] }
    })
    setMode('preview')
    setRightPanelOpen(true)
  }, [panelTask, taskRoot])
  const closePreview = (url: string) => setPreview(current => {
    if (!current) return current
    const index = current.files.findIndex(file => file.url === url)
    const files = current.files.filter(file => file.url !== url)
    return { ...current, files, active: current.active === url ? files[Math.min(index, files.length - 1)]?.url : current.active }
  })
  const editPreview = useCallback((slotId: string, file: PreviewFile) => {
    setPendingOpen(prev => ({
      slotId,
      fileUrl: file.url,
      filename: file.name,
      ...(file.diskPath ? { filePath: file.diskPath } : {}),
      seq: (prev?.seq ?? 0) + 1,
    }))
    setOffice(true)
    setSsh(false)
    setSshDraft(undefined)
    setOfficeMounted(true)
    setGit(false)
    setWorkbench(false)
  }, [])
  const openDockFile = useCallback((targetTaskId: string, path: string, options?: { line?: number; url?: string }, root = '') => {
    const file = previewFile(targetTaskId, path, options, root)
    if (!file) return
    const mod = previewModule(file.name, pluginPackages)
    if (mod) {
      editPreview(mod.slotId, file)
      return
    }
    setOffice(false); setSsh(false); setSshDraft(undefined); setGit(false); setWorkbench(false)
    setTab('chat')
    if (targetTaskId !== taskId) workspace.openTask(targetTaskId)
    setPreview(current => {
      const files = current?.taskId === targetTaskId ? current.files : []
      return { taskId: targetTaskId, active: file.url, files: files.some(item => item.url === file.url)
        ? files.map(item => item.url === file.url ? file : item) : [...files, file] }
    })
    setMode('preview')
    setRightPanelOpen(true)
  }, [pluginPackages, editPreview, taskId, workspace.openTask])
  useEffect(() => {
    const resize = () => {
      setViewport(window.innerWidth)
      setRightPanelWidth(limitPanelWidth)
    }
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])

  const updateSidebarWidth = (w: number) => {
    setSidebarWidth(w)
    try { localStorage.setItem('codex_sidebar_width', String(w)) } catch {}
  }

  const updateRightPanelWidth = (w: number) => {
    setRightPanelWidth(w)
    try { localStorage.setItem('codex_right_panel_width', String(w)) } catch {}
  }

  useEffect(() => {
    const syncTheme = () => {
      setDark(document.body.hasAttribute('data-ds-dark-theme'))
    }
    const observer = new MutationObserver(syncTheme)
    observer.observe(document.body, { attributes: true, attributeFilter: ['data-ds-dark-theme'] })
    return () => { observer.disconnect() }
  }, [])

  const handleToggleCollapse = () => {
    setSidebarCollapsed(prev => !prev)
  }

  const handleNewChat = () => {
    setOffice(false)
    setWorkbench(false)
    setGit(false)
    setSsh(false)
    setSshDraft(undefined)
    setNewChatVersion(version => version + 1)
    setTab('chat')
    workspace.startNewSession()
  }

  const sidebar = <Sidebar {...{
    tasks: workspace.tasks,
    sidebar: workspace.sidebar,
    projects: workspace.projects,
    mode: workspace.sidebarMode,
    onModeChange: workspace.changeSidebarMode,
    onRemoveWorkspace: workspace.removeWorkspace,
    onRenameWorkspace: workspace.renameWorkspace,
    onUpdateSession: workspace.updateSession,
    onDeleteSession: workspace.deleteSession,
    selectedId: workspace.isChild ? workspace.parentId : workspace.taskId,
    activeTaskId: workspace.taskId,
    workspace: workspace.activeWorkspace ?? workspace.info?.workspace ?? '',
    workspaces: workspace.workspaces,
    activeWorkspace: workspace.activeWorkspace,
    onSelectWorkspace: workspace.selectWorkspace,
    onAddWorkspace: workspace.openFolderDialog,
    dark,
    collapsed: sidebarCollapsed,
    width: sidebarWidth,
    onToggleCollapse: handleToggleCollapse,
    onNew: handleNewChat,
    onSelect: id => { setTab('chat'); workspace.openTask(id) },
    onToggleTheme: () => {
      toggleTheme()
      setDark(document.body.hasAttribute('data-ds-dark-theme'))
    },
    onOpenSettings: workspace.openSettings,
  }} />

  const gitWorkspace = workspace.task?.workspace ?? workspace.activeWorkspace ?? workspace.info?.workspace ?? ''
  const actualSidebarWidth = sidebarCollapsed ? 0 : sidebarWidth
  const openSshChat = useCallback((id: string) => {
    setSsh(false); setSshDraft(undefined); setGit(false); setWorkbench(false); setTab('chat'); workspace.openTask(id)
  }, [workspace.openTask])
  const toggleFollowAi = useCallback((enabled: boolean) => {
    setFollowAi(enabled)
    if (!enabled) setAiFocus(undefined)
    try { localStorage.setItem('ssh_follow_ai', String(enabled)) } catch {}
  }, [])
  const tasksLookupRef = useRef({ task: workspace.task, allTasks: workspace.allTasks })
  tasksLookupRef.current = { task: workspace.task, allTasks: workspace.allTasks }
  const titleForTask = useCallback((id: string) => {
    const { task, allTasks } = tasksLookupRef.current
    return (task?.task_id === id ? task : allTasks.find(item => item.task_id === id))?.title ?? undefined
  }, [])
  const diagnoseSsh = useCallback((text: string) => setSshDraft({ text }), [])
  const sshContextValue = useMemo(() => ({
    access: { ...(taskId ? { task_id: taskId } : {}) },
    openTask: openSshChat,
    aiFocus: aiFocus?.taskId === taskId ? aiFocus : undefined,
    followAi,
    onToggleFollowAi: toggleFollowAi,
    titleFor: titleForTask,
    ...(gitWorkspace ? { diagnose: diagnoseSsh } : {}),
  }), [taskId, openSshChat, aiFocus, followAi, toggleFollowAi, titleForTask, gitWorkspace, diagnoseSsh])
  const isHome = !office && !ssh && !git && !workbench && tab !== 'skill-pages'
  const showInspector = isHome && rightPanelOpen && (!workspace.heroPhase || Boolean(tabs))
  const viewingFile = showInspector && mode === 'preview' && Boolean(tabs?.files.length)
  const overlay = showInspector && (viewport < 860 || (viewingFile && reading))
  const showHomeSidebar = !sidebarCollapsed && isHome && !viewingFile && !overlay
  const inspectorWidth = viewingFile ? previewWidth(viewport, preferredPreview) : rightPanelWidth
  useEffect(() => { setReading(false) }, [viewingFile, panelTask])
  const showConversation = useCallback(() => {
    setReading(false)
    if (viewport < 860) setRightPanelOpen(false)
  }, [viewport])
  useEffect(() => {
    if (!overlay) return
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      showConversation()
    }
    window.addEventListener('keydown', escape)
    window.addEventListener('quickagent:preview-escape', showConversation)
    return () => {
      window.removeEventListener('keydown', escape)
      window.removeEventListener('quickagent:preview-escape', showConversation)
    }
  }, [overlay, showConversation])

  return (
    <ReviewProvider task={taskId ? workspace.task?.task_id : panelTask} events={workspace.session.events} open={openPreview} onInsert={showConversation}>
    <div className={css.appFrame} data-ds-dark-theme={dark ? '' : undefined}>
      {/* 1. Activity Dock (48px fixed on left) */}
      <CodexDock
        activeTab={office ? 'office' : ssh ? 'ssh' : git ? 'git' : workbench ? 'skills' : tab === 'skill-pages' ? 'plugins' : 'home'}
        onSelectTab={selected => {
          if (selected === 'home' && sidebarCollapsed) setSidebarCollapsed(false)
          setSsh(selected === 'ssh')
          if (selected === 'ssh') setSshMounted(true)
          if (selected !== 'ssh') setSshDraft(undefined)
          if (selected === 'office') {
            if (office) setOfficeResetSignal(n => n + 1)
            setOffice(true)
            setOfficeMounted(true)
            setGit(false)
            setWorkbench(false)
            if (tab === 'skill-pages') setTab('chat')
            return
          }
          setOffice(false)
          setGit(selected === 'git')
          if (selected === 'plugins') {
            setWorkbench(false)
            setTab('skill-pages')
            return
          }
          if (tab === 'skill-pages') setTab('chat')
          if (selected === 'skills') setWorkbench(true)
          else if (selected === 'home') setWorkbench(false)
        }}
        dark={dark}
        onNewChat={handleNewChat}
        onOpenSettings={workspace.openSettings}
        onToggleTheme={() => {
          toggleTheme()
          setDark(document.body.hasAttribute('data-ds-dark-theme'))
        }}
      />

      {/* 2. Codex Sidebar (collapsible & resizable; kept mounted for instant Home <-> SSH switching) */}
      {!sidebarCollapsed && (
        <div className={css.sidebarCol} style={{ width: actualSidebarWidth, display: showHomeSidebar ? undefined : 'none' }}>
          <HiddenFreeze hidden={!showHomeSidebar}>
            {sidebar}
          </HiddenFreeze>
        </div>
      )}

      {/* Drag handle for Sidebar */}
      {!sidebarCollapsed && (
        <div
          className={css.dragHandle}
          style={{ display: showHomeSidebar ? undefined : 'none' }}
          onPointerDown={(e) => {
            startHorizontalResize({
              event: e,
              startWidth: sidebarWidth,
              direction: 1,
              min: 200,
              max: 420,
              onWidth: setSidebarWidth,
              onCommit: updateSidebarWidth,
            })
          }}
        />
      )}

      {/* 3. Center Main Column (Header + Conversation + Floating Composer) */}
      <div className={css.centerCol}>
        <Suspense fallback={<div role="status">正在加载工具…</div>}>
        {officeMounted && (
          <div className={css.dockedView} style={{ display: office ? 'flex' : 'none' }}>
            <div className={css.dockedPage}>
              <Suspense fallback={<div role="status">正在加载办公工具…</div>}>
              <OfficeStudioView
                workspaceRoot={gitWorkspace}
                resetSignal={officeResetSignal}
                pendingOpen={pendingOpen}
                theme={dark ? 'dark' : 'light'}
                onStudioContext={setOfficeViewContext}
                onAskAi={handleOfficeAskAi}
                onManagePlugins={() => {
                  setOffice(false)
                  setWorkbench(false)
                  setGit(false)
                  setTab('skill-pages')
                }}
              />
              </Suspense>
            </div>
            <HiddenFreeze hidden={!office}>
              <CodeChatDock
                key="office"
                workspace={gitWorkspace}
                onOpenInChat={id => { setOffice(false); setOfficeDraft(undefined); setWorkbench(false); setTab('chat'); workspace.openTask(id) }}
                onFilePreview={openDockFile}
                diagnostic={officeDraft}
                viewContext={officeViewContext}
                sessions={workspace.allTasks}
                embeddedLauncher
                openSignal={officeChatOpenSignal}
              />
            </HiddenFreeze>
          </div>
        )}
        {sshMounted && <div className={css.dockedView} style={{ display: ssh ? 'flex' : 'none' }}>
          <SshContext.Provider value={sshContextValue}>
            <div className={css.dockedPage}><PluginPageHost owner="ssh" page="workbench" workspaceRoot={gitWorkspace} theme={dark ? 'dark' : 'light'} onStudioContext={setSshViewContext} /></div>
          </SshContext.Provider>
          <HiddenFreeze hidden={!ssh}>
            <CodeChatDock key="ssh" workspace={gitWorkspace} onOpenInChat={openSshChat} onFilePreview={openDockFile} diagnostic={sshDraft} viewContext={sshViewContext} sessions={workspace.allTasks} embeddedLauncher linkedTaskId={taskId} linkedSession={workspace.session} openSignal={sshChatOpenSignal} />
          </HiddenFreeze>
        </div>}
        {!office && !ssh && (git ? <div className={css.dockedView}>
          <div className={css.dockedPage}>
            <PluginPageHost key={gitWorkspace} owner="git" page="history" workspaceRoot={gitWorkspace}>
              {panelTask && taskRoot === gitWorkspace
                ? <ProjectArchive key={panelTask} id={panelTask} initialTab="全部资料" open={(path, options) => {
                    setGit(false)
                    setWorkbench(false)
                    setTab('chat')
                    openPreview(path, options)
                  }} />
                : <button type="button" onClick={() => {
                    setGit(false)
                    setWorkbench(false)
                    setTab('chat')
                    void openArchive()
                  }}>打开工程资料建档</button>}
            </PluginPageHost>
          </div>
          {gitWorkspace && <CodeChatDock key="git" workspace={gitWorkspace} sessions={workspace.allTasks} onOpenInChat={id => { setGit(false); setWorkbench(false); setTab('chat'); workspace.openTask(id) }} onFilePreview={openDockFile} />}
        </div>
          : workbench ? (() => {
            const activeBlueprintWorkspace = blueprintWorkspace || gitWorkspace
            const knownProjects = workspace.projects.some(p => p.path === gitWorkspace) || !gitWorkspace
              ? workspace.projects
              : [{ path: gitWorkspace, title: gitWorkspace.split(/[\\/]/).filter(Boolean).pop() ?? gitWorkspace }, ...workspace.projects]
            return <div className={css.workbenchShell}>
              <div className={css.workbenchTopBar}>
                <div className={css.workbenchTabs} role="tablist" aria-label="流程与蓝图模式">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={workbenchMode === 'flows'}
                    className={css.workbenchTab}
                    onClick={() => setWorkbenchMode('flows')}
                  >
                    历史编排与技能
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={workbenchMode === 'blueprint'}
                    className={css.workbenchTab}
                    onClick={() => setWorkbenchMode('blueprint')}
                  >
                    <ParchmentQuillIcon size={14} variant="line" />
                    <span>架构蓝图与最短路径</span>
                  </button>
                </div>
                <span className={css.workbenchHint}>
                  {workbenchMode === 'flows'
                    ? '查看历史会话编排代码，或一键提炼为架构蓝图最短路径'
                    : '代码表示蓝图 · 架构画布 + 从历史会话提炼的可复用最短路径'}
                </span>
              </div>
              <div className={css.workbenchBody}>
                {workbenchMode === 'blueprint' ? (
                  <div className={css.dockedView}>
                    <BlueprintContext.Provider value={{
                      sendToAi: sendBlueprintCommand,
                      refreshSignal: `${workspace.session.task?.status ?? ''}:${blueprintRefreshSeq}`,
                      projects: knownProjects,
                      selectWorkspace: selectBlueprintWorkspace,
                      sessions: workspace.allTasks,
                      openSession: id => { setWorkbench(false); setTab('chat'); workspace.openTask(id) },
                    }}>
                      <div className={css.dockedPage}><PluginPageHost owner="blueprint" page="workbench" workspaceRoot={activeBlueprintWorkspace} theme={dark ? 'dark' : 'light'} /></div>
                    </BlueprintContext.Provider>
                    {activeBlueprintWorkspace && (
                      <BlueprintAgentDock
                        key={`blueprint-agent:${activeBlueprintWorkspace}`}
                        workspace={activeBlueprintWorkspace}
                        command={blueprintCommand}
                        onFinished={() => setBlueprintRefreshSeq(n => n + 1)}
                        onFilePreview={openDockFile}
                        onOpenTask={id => { setWorkbench(false); setTab('chat'); workspace.openTask(id) }}
                      />
                    )}
                  </div>
                ) : (
                  <Suspense fallback={<div role="status">正在加载工作台…</div>}>
                  <SkillWorkbench tasks={workspace.allTasks} projects={workspace.projects} defaultWorkspace={workspace.info?.workspace ?? ''} onOpenChat={id => { setWorkbench(false); setTab('chat'); workspace.openTask(id) }} onDistillToBlueprint={distillTaskToBlueprint} onFilePreview={openDockFile} pageRequest={dailyReportPage} theme={dark ? 'dark' : 'light'} />
                  </Suspense>
                )}
              </div>
            </div>
          })()
            : tab === 'skill-pages' ? <SkillPackagesPage workspace={workspace} theme={dark ? 'dark' : 'light'} onBack={() => setTab('chat')} onOpenInChat={id => { setWorkbench(false); setTab('chat'); workspace.openTask(id) }} onFilePreview={openDockFile} /> : null)}
        </Suspense>
        <div style={{ display: isHome ? 'flex' : 'none', flex: 1, flexDirection: 'row', minHeight: 0, minWidth: 0, overflow: 'hidden', position: 'relative' }}>
          <div style={{ display: 'flex', flex: 1, flexDirection: 'column', minHeight: 0, minWidth: 0, overflow: 'hidden' }}>
            <HiddenFreeze hidden={!isHome}>
              {workspace.heroPhase ? (
                <HeroPage key={newChatVersion} workspace={workspace} onArchive={openArchive} />
              ) : (
                <ConversationPage
                  workspace={workspace}
                  tab={tab}
                  setTab={setTab}
                  rightPanelOpen={rightPanelOpen}
                  onFilePreview={openPreview}
                  onToggleRightPanel={() => setRightPanelOpen(v => !v)}
                />
              )}
            </HiddenFreeze>
          </div>
          {BLUEPRINT_OBSERVER_ENABLED && !workspace.heroPhase && workspace.task && (
            <Suspense fallback={null}><BlueprintObserverHost
              watchedTask={workspace.task}
              watchedEvents={workspace.session.events}
              watchedRunning={workspace.running}
              workspaceRoot={workspace.task.workspace ?? workspace.activeWorkspace ?? workspace.info?.workspace ?? ''}
              onMainSessionUpdated={workspace.session.reload}
              onOpenTask={workspace.openTask}
              onFilePreview={openDockFile}
            /></Suspense>
          )}
        </div>
      </div>

      {/* Drag handle for Right Panel */}
      {showInspector && !overlay && (
        <div
          className={css.dragHandle}
          role="separator" aria-orientation="vertical" aria-label="调整预览抽屉宽度"
          title={viewingFile ? '拖动调整面板宽度，双击恢复默认' : '拖动调整面板宽度'}
          onDoubleClick={viewingFile ? () => {
            setPreferredPreview(0)
            try { localStorage.removeItem('codex_document_width') } catch {}
          } : undefined}
          onPointerDown={(e) => {
            startHorizontalResize({
              event: e,
              startWidth: inspectorWidth,
              direction: -1,
              min: viewingFile ? 380 : 300,
              max: () => viewingFile ? window.innerWidth - 446 : limitPanelWidth(1100),
              onWidth: viewingFile ? setPreferredPreview : setRightPanelWidth,
              onCommit: viewingFile ? w => {
                setPreferredPreview(w)
                try { localStorage.setItem('codex_document_width', String(w)) } catch {}
              } : updateRightPanelWidth,
            })
          }}
        />
      )}

      {/* 4. Right Inspector Panel (Changes, Sources) */}
      {showInspector && (
        <Suspense fallback={<div role="status">正在加载预览…</div>}>
        <CodexRightPanel
          width={overlay ? viewport : inspectorWidth}
          overlay={overlay}
          onExpand={viewingFile && viewport >= 860 ? () => setReading(x => !x) : undefined}
          mode={tabs ? mode : 'changes'}
          files={tabs?.files}
          activeFile={tabs?.active}
          theme={dark ? 'dark' : 'light'}
          onMode={next => {
            if (next !== 'changes' && panelTask) setPreview(current => current?.taskId === panelTask ? current : { taskId: panelTask, files: [], active: undefined })
            if (next === 'archive') setRightPanelWidth(width => limitPanelWidth(Math.max(480, width)))
            setMode(next)
          }}
          onSelectFile={url => setPreview(current => current ? { ...current, active: url } : current)}
          onCloseFile={closePreview}
          onFilePreview={openPreview}
          onEdit={editPreview}
          taskId={panelTask}
          running={workspace.running}
          onChangesUpdated={workspace.session.reload}
          workspacePath={workspace.task?.workspace ?? workspace.activeWorkspace ?? workspace.info?.workspace ?? ''}
          events={workspace.session.events}
          onClose={() => setRightPanelOpen(false)}
        />
        </Suspense>
      )}

      <ShellSetupDialog
        enabled={!git && !workbench && tab !== 'skill-pages' && !workspace.settingsOpen && isCodeShellContext(workspace.taskId, workspace.task, workspace.sidebarMode, workspace.activeWorkspace ?? '')}
        scope={workspace.taskId ?? workspace.activeWorkspace ?? ''}
        onReady={workspace.refreshInfoAndSettings}
      />
      {workspace.settingsOpen && <Suspense fallback={null}>
      <SettingsModal
        open={workspace.settingsOpen}
        activeTab={workspace.settingsTab}
        workspacePath={workspace.info?.workspace ?? ''}
        onSelectTab={workspace.setSettingsTab}
        onClose={workspace.closeSettings}
        onThemeChanged={() => { setDark(document.body.hasAttribute('data-ds-dark-theme')) }}
        onSaved={workspace.refreshInfoAndSettings}
      />
      </Suspense>}

      {workspace.folderDialogOpen && <Suspense fallback={null}>
      <WorkspaceModal
        open={workspace.folderDialogOpen}
        onClose={workspace.closeFolderDialog}
        onAddWorkspace={workspace.addWorkspace}
      />
      </Suspense>}
      <AppDialogHost />
    </div>
    </ReviewProvider>
  )
}
