import type { ComponentType } from 'react'
import type { SkillPackage } from '../api.ts'
import type { PageContribution, PluginPageProps } from './protocol.ts'

export interface PagesSnapshot {
  packages: readonly SkillPackage[]
  pages: readonly PageContribution[]
  errors: Readonly<Record<string, string>>
}

/**
 * The page seat every mounted plugin contributes into.
 *
 * Contributions are owned by the package that registered them: a page only
 * counts while its package is installed, enabled, and in the same scope, so a
 * disabled or re-scoped package cannot leave a page behind. The disposer a
 * registration returns is idempotent — the page manager calls it in reverse
 * order when the package goes away.
 */
export class PluginPagesStore {
  private snapshot: PagesSnapshot = { packages: [], pages: [], errors: {} }
  private listeners = new Set<() => void>()

  getSnapshot = (): PagesSnapshot => this.snapshot

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  private publish(next: PagesSnapshot): void {
    this.snapshot = next
    for (const listener of this.listeners) listener()
  }

  setPackages(packages: readonly SkillPackage[]): void {
    this.publish({ ...this.snapshot, packages })
  }

  setError(owner: string, message: string): void {
    const errors = { ...this.snapshot.errors }
    if (message) errors[owner] = message
    else delete errors[owner]
    this.publish({ ...this.snapshot, errors })
  }

  /**
   * Contribute one page. The package must be installed and enabled in the
   * scope it claims, and the page must be one the package itself declares.
   * @param owner - the package registering the page.
   * @param id - declared page id.
   * @param entry - declared page entry.
   * @param component - the page to render.
   * @returns idempotent cleanup removing the contribution.
   */
  register(owner: SkillPackage, id: string, entry: string, component: ComponentType<PluginPageProps>): () => void {
    const installed = this.snapshot.packages.find(item => item.id === owner.id && item.scope === owner.scope && item.enabled)
    if (!installed || owner.scope === null || !installed.pages.some(page => page.id === id && page.entry === entry)) {
      throw new Error('页面贡献必须属于当前插件声明和作用域。')
    }
    if (this.snapshot.pages.some(page => page.owner === owner.id && page.id === id)) throw new Error('插件页面重复注册。')
    const contribution: PageContribution = { owner: owner.id, scope: owner.scope, id, entry, component }
    this.publish({ ...this.snapshot, pages: [...this.snapshot.pages, contribution] })
    let disposed = false
    return () => {
      if (disposed) return
      disposed = true
      this.publish({ ...this.snapshot, pages: this.snapshot.pages.filter(page => page !== contribution) })
    }
  }
}
