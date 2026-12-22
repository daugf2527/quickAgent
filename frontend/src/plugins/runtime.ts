import * as React from 'react'
import { builtinFrontends } from '../builtin_plugins/index.ts'
import { HtmlPluginPage } from './html-page.tsx'
import { createPluginHost } from './host.ts'
import { usePluginTools } from './react.tsx'
import type { api, SkillPackage } from '../api.ts'
import type { PluginPagesStore } from './pages.ts'
import type { FrontendPlugin, FrontendPluginContext, FrontendPluginUi } from './protocol.ts'

/** The React face a page module is handed instead of importing the primitives itself. */
const pluginUi: FrontendPluginUi = { React, usePluginTools }

/** One enabled package: the scope it mounted under, and every cleanup it registered. */
interface Mounted {
  readonly scope: number
  readonly disposers: Array<() => void>
}

/**
 * Drives the page seat: polls `/agent/skill-packages` every 30 seconds, mounts the
 * page module of every enabled package, and disposes a package's pages in
 * reverse order the moment it is disabled, removed, or re-scoped.
 */
export class PluginPageManager {
  private readonly mounted = new Map<string, Mounted>()
  private timer: ReturnType<typeof setInterval> | undefined
  private alive = false
  private syncing = false
  private previous = ''

  constructor(private readonly agentApi: typeof api, private readonly pages: PluginPagesStore) {}

  /** Start polling; the returned promise settles once the first poll is done. */
  start(): Promise<void> {
    if (this.alive) return Promise.resolve()
    this.alive = true
    this.timer = setInterval(() => { if (typeof document === 'undefined' || !document.hidden) void this.sync() }, 30000)
    return this.sync()
  }

  /** Stop polling and dispose every mounted page. */
  async stop(): Promise<void> {
    this.alive = false
    if (this.timer !== undefined) clearInterval(this.timer)
    this.timer = undefined
    for (const id of [...this.mounted.keys()]) this.unmount(id)
  }

  /** Run one package plus its declared pages, in the order the pages declare them. */
  private async modules(owner: SkillPackage): Promise<FrontendPlugin[]> {
    const result: FrontendPlugin[] = []
    const frames = owner.pages.filter(page => page.renderer === 'react')
    if (owner.origin === 'builtin' && frames.length) {
      const load = builtinFrontends[owner.id]
      if (!load) throw new Error('项目未注册此插件的前端模块。')
      result.push((await load()).default)
    }
    const seen = new Set<string>()
    for (const page of owner.origin === 'external' ? frames : []) {
      if (seen.has(page.entry)) continue
      seen.add(page.entry)
      const url = `/agent/skill-packages/${encodeURIComponent(owner.id)}/pages/${encodeURIComponent(page.id)}/index?scope=${owner.scope}`
      const loaded: { default: FrontendPlugin } = await import(/* @vite-ignore */ url)
      result.push(loaded.default)
    }
    const html = owner.pages.filter(page => page.renderer === 'html')
    if (html.length) {
      result.push({ name: owner.id, apply(ctx) { for (const page of html) ctx.registerPage(page.id, page.entry, HtmlPluginPage) } })
    }
    return result
  }

  private unmount(id: string): void {
    const mounted = this.mounted.get(id)
    if (mounted === undefined) return
    this.mounted.delete(id)
    for (const dispose of [...mounted.disposers].reverse()) {
      try { dispose() } catch {}
    }
  }

  private async mount(owner: SkillPackage): Promise<void> {
    const disposers: Array<() => void> = []
    const context: FrontendPluginContext = {
      agentApi: this.agentApi,
      pluginPages: this.pages,
      pluginHost: createPluginHost(this.agentApi, owner),
      pluginUi,
      registerPage: (id, entry, component) => { disposers.push(this.pages.register(owner, id, entry, component)) },
      onDispose: cleanup => { disposers.push(cleanup) },
    }
    try {
      for (const plugin of await this.modules(owner)) {
        if (plugin.name !== owner.id || typeof plugin.apply !== 'function') throw new Error('前端模块必须按插件协议导出 name 和 apply。')
        const returned = await plugin.apply(context, { owner })
        if (typeof returned === 'function') disposers.push(returned)
      }
    } catch (reason) {
      if (this.alive) this.pages.setError(owner.id, String(reason))
      for (const dispose of [...disposers].reverse()) {
        try { dispose() } catch {}
      }
      return
    }
    if (!this.alive || owner.scope === null) {
      for (const dispose of [...disposers].reverse()) {
        try { dispose() } catch {}
      }
      return
    }
    this.mounted.set(owner.id, { scope: owner.scope, disposers })
    const registered = this.pages.getSnapshot().pages
    const declared = owner.pages.filter(page => page.renderer === 'react' && owner.origin === 'builtin')
    const missing = declared.some(page => !registered.some(item => item.owner === owner.id && item.id === page.id))
    this.pages.setError(owner.id, missing ? '前端插件未注册其声明的页面。' : '')
  }

  /** Poll the backend once: reconcile the page list and mount or unmount packages. */
  async sync(): Promise<void> {
    if (!this.alive || this.syncing) return
    this.syncing = true
    try {
      const { packages } = await this.agentApi.skillPackages()
      if (!this.alive) return
      const serialized = JSON.stringify(packages)
      if (serialized !== this.previous) {
        this.pages.setPackages(packages)
        this.previous = serialized
      }
      for (const [id, old] of this.mounted) {
        if (!packages.some(pkg => pkg.id === id && pkg.enabled && pkg.scope === old.scope)) {
          this.unmount(id)
          this.pages.setError(id, '')
        }
      }
      for (const owner of packages.filter(pkg => pkg.enabled && pkg.scope !== null && pkg.pages.length)) {
        if (this.mounted.has(owner.id)) continue
        await this.mount(owner)
      }
    } catch (reason) {
      if (this.alive) this.pages.setError('host', String(reason))
    } finally {
      this.syncing = false
    }
  }
}
