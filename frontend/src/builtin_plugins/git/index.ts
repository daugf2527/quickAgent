import type { FrontendPlugin } from '../../plugins/protocol.ts'
import GitPage from './page.tsx'

const plugin: FrontendPlugin = {
  name: 'git',
  apply(ctx) {
    ctx.registerPage('history', 'git.history', GitPage)
  },
}
export default plugin
