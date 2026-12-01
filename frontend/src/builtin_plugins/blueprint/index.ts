import type { FrontendPlugin } from '../../plugins/protocol.ts'
import Workbench from './page.tsx'

export default {
  name: 'blueprint',
  apply(ctx) { ctx.registerPage('workbench', 'blueprint.workbench', Workbench) },
} satisfies FrontendPlugin

