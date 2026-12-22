import type * as ReactNS from 'react'
import type { ComponentType } from 'react'
import type { api, SkillPackage } from '../api.ts'
import type { PluginPagesStore } from './pages.ts'
import type { PluginHost } from './host.ts'

import type { PendingOpen, PreviewTheme } from '../filePreview.ts'

export interface StudioViewContext {
  readonly plugin: string
  readonly id: string
  readonly badge: string
  readonly detail: string
  readonly text: string
}
export interface StudioAskAiRequest {
  readonly plugin: string
  readonly prompt?: string | undefined
}
export const DB_SYNC_EVENT = 'quickagent:db-sync'
export interface DbStudioSyncAction {
  readonly action: 'save_connection' | 'inspect' | 'query' | 'explain' | 'execute' | 'focus_view'
  readonly connectionId?: string | undefined
  readonly sqlitePath?: string | undefined
  readonly schema?: string | undefined
  readonly table?: string | undefined
  readonly sql?: string | undefined
  readonly column?: string | undefined
  readonly row?: number | undefined
  readonly offset?: number | undefined
  readonly range?: string | undefined
  readonly findColumn?: string | undefined
  readonly findValue?: string | undefined
}
export const EXCEL_SYNC_EVENT = 'quickagent:excel-sync'
export interface ExcelStudioSyncAction {
  readonly path?: string | undefined
  readonly sheet?: string | undefined
  readonly range?: string | undefined
  readonly column?: string | undefined
  readonly row?: number | undefined
  readonly findColumn?: string | undefined
  readonly findValue?: string | undefined
}
export const DAILY_REPORT_SYNC_EVENT = 'quickagent:daily-report-sync'
export interface DailyReportSyncAction {
  readonly action: 'prepare_draft' | 'write_guide' | 'submit' | 'today_activity' | 'list'
  readonly reportDate?: string | undefined
  readonly content?: string | undefined
}
export interface PluginPageProps {
  children?: ReactNS.ReactNode
  workspaceRoot: string
  owner: SkillPackage
  pageId: string
  pendingOpen?: PendingOpen | undefined
  theme?: PreviewTheme | undefined
  onStudioContext?: ((context: StudioViewContext | null) => void) | undefined
  onAskAi?: ((request: StudioAskAiRequest) => void) | undefined
}
/** Tools a page may call: only the ones its own package declares. */
export interface PluginPageTools {
  call<T>(name: string, args: unknown): Promise<T>
}
/** The React face a page module gets handed instead of importing the primitives itself. */
export interface FrontendPluginUi {
  readonly React: typeof ReactNS
  readonly usePluginTools: (owner: SkillPackage) => PluginPageTools
}
/** What a frontend module receives: the host API, its page seat, and its own scoped transport. */
export interface FrontendPluginContext {
  readonly agentApi: typeof api
  readonly pluginPages: PluginPagesStore
  readonly pluginHost: PluginHost
  readonly pluginUi: FrontendPluginUi
  /** Contribute one page the package declares; the manager disposes it on unload. */
  registerPage(id: string, entry: string, component: ComponentType<PluginPageProps>): void
  /** Register a cleanup that runs when the package unloads. */
  onDispose(cleanup: () => void): void
}
/** One registration contract for project modules and installed modules alike. */
export interface FrontendPlugin {
  readonly name: string
  readonly requires?: readonly string[]
  apply(ctx: FrontendPluginContext, options: { owner: SkillPackage }): void | (() => void) | Promise<void | (() => void)>
}
export interface PageContribution {
  owner: string
  scope: number
  id: string
  entry: string
  component: ComponentType<PluginPageProps>
}
