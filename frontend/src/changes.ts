import type { AgentEvent, ChangesSummary } from './api.ts'

// Older events were persisted before the server filtered generated output.
const generatedPathComponents = new Set(['.git', '.codex-workspace-mcp', 'node_modules', 'target', 'dist', 'build', '.venv', '__pycache__'])

export function visibleChanges(summary: ChangesSummary): ChangesSummary {
  const files = summary.files.filter(file => file.path && !file.path.split(/[\\/]/).some(part => generatedPathComponents.has(part)))
  return {
    ...summary,
    files,
    total: files.length,
    added: files.reduce((sum, file) => sum + (file.reverted ? 0 : file.added), 0),
    deleted: files.reduce((sum, file) => sum + (file.reverted ? 0 : file.deleted), 0),
    reverted: files.length > 0 && files.every(file => file.reverted),
    undo_available: summary.undo_available && files.some(file => !file.reverted),
  }
}

const byEvent = new WeakMap<AgentEvent, ChangesSummary>()

/** Last server-recorded net change summary for each turn; no inferred edits. */
export function changeSummaries(events: readonly AgentEvent[]): Map<number, ChangesSummary> {
  const summaries = new Map<number, ChangesSummary>()
  for (const event of events) {
    if (event.type !== 'workspace/changes') continue
    const data = event.data as unknown as ChangesSummary
    if (typeof data.turn === 'number' && Array.isArray(data.files)) {
      const summary = byEvent.get(event) ?? visibleChanges(data)
      byEvent.set(event, summary)
      summaries.set(data.turn, summary)
    }
  }
  return summaries
}
