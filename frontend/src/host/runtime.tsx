import { createContext, useContext, useMemo, useSyncExternalStore, type ReactNode } from 'react'
import { api } from '../api.ts'
import { CodeChat } from '../codeChat.ts'
import { PluginPagesStore, type PagesSnapshot } from '../plugins/pages.ts'
import { PluginPageManager } from '../plugins/runtime.ts'

/** Everything a page needs from the shell: the API, the dock's chat, and the plugin seats. */
export interface HostRuntime {
  readonly agentApi: typeof api
  readonly codeChat: CodeChat
  readonly pluginPages: PluginPagesStore
  readonly pluginManager: PluginPageManager
  dispose(): Promise<void>
}

/** A runtime to mount pages with: harnesses only supply the seats their page uses. */
export type HostRuntimeInput = Pick<HostRuntime, 'agentApi'> & Partial<HostRuntime>

/** Build the shell's runtime: one chat, one page seat, and the package poller driving it. */
export function createHostRuntime(): HostRuntime {
  const codeChat = new CodeChat()
  const pluginPages = new PluginPagesStore()
  const pluginManager = new PluginPageManager(api, pluginPages)
  pluginManager.start()
  return {
    agentApi: api,
    codeChat,
    pluginPages,
    pluginManager,
    dispose: () => pluginManager.stop(),
  }
}

/** Fill in whatever the caller left out, so every reader gets a complete runtime. */
function complete(input: HostRuntimeInput): HostRuntime {
  const codeChat = input.codeChat ?? new CodeChat()
  const pluginPages = input.pluginPages ?? new PluginPagesStore()
  const pluginManager = input.pluginManager ?? new PluginPageManager(input.agentApi, pluginPages)
  return {
    agentApi: input.agentApi,
    codeChat,
    pluginPages,
    pluginManager,
    dispose: input.dispose ?? (async () => { await pluginManager.stop() }),
  }
}

const HostRuntimeContext = createContext<HostRuntime | null>(null)

export function HostRuntimeProvider({ runtime, children }: { runtime: HostRuntimeInput; children: ReactNode }) {
  const value = useMemo(() => complete(runtime), [runtime])
  return <HostRuntimeContext.Provider value={value}>{children}</HostRuntimeContext.Provider>
}

export function useHostRuntime(): HostRuntime {
  const runtime = useContext(HostRuntimeContext)
  if (runtime === null) throw new Error('页面宿主运行时尚未挂载。')
  return runtime
}

export function useAgentApi(): typeof api {
  return useHostRuntime().agentApi
}

export function useCodeChat(): CodeChat {
  return useHostRuntime().codeChat
}

export function usePluginPages(): PluginPagesStore {
  return useHostRuntime().pluginPages
}

/** The live package/page/error snapshot, for the views that list what is installed. */
export function usePluginPagesSnapshot(): PagesSnapshot {
  const pages = usePluginPages()
  return useSyncExternalStore(pages.subscribe, pages.getSnapshot)
}
