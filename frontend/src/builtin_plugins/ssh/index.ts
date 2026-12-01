import type { FrontendPlugin } from '../../plugins/protocol.ts'
import Workbench from './page.tsx'

export default {
  name: 'ssh',
  apply(ctx) { ctx.registerPage('workbench', 'ssh.workbench', Workbench) },
} satisfies FrontendPlugin
