import { useMemo } from 'react'
import { useAgentApi } from '../host/runtime.tsx'
import type { SkillPackage } from '../api.ts'
import type { PluginPageTools } from './protocol.ts'

/** The pages' own tools: only those their package declares, through its scoped seat. */
export function usePluginTools(owner: SkillPackage): PluginPageTools {
  const api = useAgentApi()
  return useMemo(() => ({
    call: <T,>(name: string, args: unknown): Promise<T> => {
      if (!owner.enabled || !owner.tools.includes(name)) return Promise.reject(new Error('工具不属于当前插件。'))
      return api.skillTool<T>(owner.id, name, args)
    },
  }), [api, owner.id, owner.scope, owner.enabled, owner.tools])
}
