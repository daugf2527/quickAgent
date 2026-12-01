import type { FrontendPlugin } from '../../plugins/protocol.ts'
import Workbench from './page.tsx'

export default {
  name: 'daily-report',
  apply(ctx) { ctx.registerPage('workbench', 'daily-report.workbench', Workbench) },
} satisfies FrontendPlugin
