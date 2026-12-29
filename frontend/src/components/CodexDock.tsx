import clsx from 'clsx'
import home from '../../../desktop-iced/assets/dock-icons/home.png'
import workbench from '../../../desktop-iced/assets/dock-icons/workbench.png'
import git from '../../../desktop-iced/assets/dock-icons/git.png'
import ssh from '../../../desktop-iced/assets/dock-icons/ssh.png'
import plugins from '../../../desktop-iced/assets/dock-icons/plugins.png'
import database from '../../../desktop-iced/assets/studio-icons/database.png'
import css from './CodexDock.module.css'

const STROKE = {
  width: 19, height: 19, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor',
  strokeWidth: 2, strokeLinecap: 'round', strokeLinejoin: 'round',
} as const

const tabs = [
  { id: 'home', title: '首页 / 新会话', icon: home },
  { id: 'skills', title: '流程与蓝图工作台', icon: workbench },
  { id: 'git', title: 'Git', icon: git },
  { id: 'ssh', title: '远程终端 (SSH)', icon: ssh },
  { id: 'db', title: '数据库工作台（表浏览 / SQL 查询 / 库-码诊治图）', icon: database },
  { id: 'plugins', title: '插件工具与技能页面', icon: plugins },
] as const

export type DockTab = typeof tabs[number]['id']

interface CodexDockProps {
  activeTab?: DockTab
  onSelectTab?: (tab: DockTab) => void
  onNewChat?: () => void
  onOpenSettings?: () => void
  onToggleTheme?: () => void
  hubUnread?: number | undefined
  onOpenHub?: () => void
  dark?: boolean
}

export function CodexDock({
  activeTab = 'home',
  onSelectTab,
  onNewChat,
  onOpenSettings,
  onToggleTheme,
  hubUnread,
  onOpenHub,
  dark,
}: CodexDockProps) {
  return (
    <aside className={css.dock} aria-label="应用主导航">
      <div className={css.topGroup}>
        {tabs.map(({ id, title, icon }) => (
          <button
            key={id}
            type="button"
            className={clsx(css.dockBtn, activeTab === id && css.active)}
            title={title}
            aria-label={id === 'db' ? '数据库工作台' : id === 'plugins' ? '插件工具' : title}
            aria-current={activeTab === id ? 'page' : undefined}
            onClick={() => {
              onSelectTab?.(id)
              if (id === 'home' && activeTab === 'home') onNewChat?.()
            }}
          >
            <img src={icon} width={24} height={24} alt="" draggable={false} />
          </button>
        ))}
      </div>

      <div className={css.bottomGroup}>
        {hubUnread !== undefined && <button type="button" className={css.dockBtn} data-testid="hub-open"
          aria-label="Hub" aria-haspopup="dialog" title={hubUnread ? `Hub · ${hubUnread} 未读` : 'Hub'} onClick={onOpenHub}>
          <svg {...STROKE} aria-hidden="true">
            <circle cx="12" cy="5" r="3" /><circle cx="5" cy="18" r="3" /><circle cx="19" cy="18" r="3" />
            <path d="M10.5 8 6.5 15M13.5 8l4 7M8 18h8" />
          </svg>
          {hubUnread > 0 && <span className={css.badge} data-testid="hub-unread">{hubUnread > 99 ? '99+' : hubUnread}</span>}
        </button>}
        {/* Settings / Sliders */}
        <button
          type="button"
          className={css.dockBtn}
          title="设置与首选项"
          onClick={onOpenSettings}
        >
          <svg {...STROKE} aria-hidden="true">
            <path d="M10.3 3.9a1.8 1.8 0 0 1 3.4 0l.3.9a1.8 1.8 0 0 0 2.4 1l.9-.4a1.8 1.8 0 0 1 2.4 2.4l-.4.9a1.8 1.8 0 0 0 1 2.4l.9.3a1.8 1.8 0 0 1 0 3.4l-.9.3a1.8 1.8 0 0 0-1 2.4l.4.9a1.8 1.8 0 0 1-2.4 2.4l-.9-.4a1.8 1.8 0 0 0-2.4 1l-.3.9a1.8 1.8 0 0 1-3.4 0l-.3-.9a1.8 1.8 0 0 0-2.4-1l-.9.4a1.8 1.8 0 0 1-2.4-2.4l.4-.9a1.8 1.8 0 0 0-1-2.4l-.9-.3a1.8 1.8 0 0 1 0-3.4l.9-.3a1.8 1.8 0 0 0 1-2.4l-.4-.9a1.8 1.8 0 0 1 2.4-2.4l.9.4a1.8 1.8 0 0 0 2.4-1z" />
            <circle cx="12" cy="12" r="3" />
          </svg>
        </button>

        <button
          type="button"
          className={css.dockBtn}
          title={dark ? '切换为浅色' : '切换为深色'}
          aria-label={dark ? '切换为浅色' : '切换为深色'}
          onClick={onToggleTheme}
        >
          {dark
            ? <svg {...STROKE} aria-hidden="true"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" /></svg>
            : <svg {...STROKE} aria-hidden="true"><path d="M19.5 14.6A7.5 7.5 0 0 1 9.4 4.5a.4.4 0 0 0-.5-.5 8.5 8.5 0 1 0 11.1 11.1.4.4 0 0 0-.5-.5z" /></svg>}
        </button>
      </div>
    </aside>
  )
}
