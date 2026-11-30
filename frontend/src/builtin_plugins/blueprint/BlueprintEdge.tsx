import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from '@xyflow/react'
import type { GraphEdge } from './types.ts'
import css from './style.module.css'

export type Wire = Edge<{ item: GraphEdge; inspect: (id: string) => void; highlighted: boolean }, 'blueprint'>

const tones: Record<GraphEdge['relation'], string> = {
  triggers: 'var(--bp-ui)',
  http: 'var(--bp-service)',
  calls: 'var(--bp-wire)',
  reads: 'var(--bp-store)',
  writes: 'var(--bp-store)',
  emits: 'var(--bp-external)',
  must_sync: 'var(--bp-test)',
  guards: 'var(--bp-test)',
  extends: '#a855f7',
  composes: '#0ea5e9',
}

const prefixIcon: Partial<Record<GraphEdge['relation'], string>> = {
  extends: '◆ ',
  composes: '● ',
  calls: '▶ ',
  triggers: '⚡ ',
}

export function BlueprintEdge({ id, data, selected, ...points }: EdgeProps<Wire>) {
  const [path, x, y] = getBezierPath(points)
  if (!data) return null
  const { item, inspect, highlighted } = data
  const critical = item.severity === 'critical'
  const dashed = item.relation === 'must_sync' || item.relation === 'guards' || item.relation === 'extends'
  const stroke = critical ? 'var(--bp-ui)' : tones[item.relation]
  const labelText = (prefixIcon[item.relation] ?? '') + (item.label || item.relation)

  return <>
    <BaseEdge
      id={id}
      path={path}
      interactionWidth={20}
      style={{
        stroke,
        strokeWidth: selected || highlighted ? 3.2 : item.relation === 'composes' || item.relation === 'extends' ? 2.4 : 2,
        ...(dashed ? { strokeDasharray: item.relation === 'extends' ? '5 4' : '6 4' } : {}),
        ...(critical || highlighted ? { filter: `drop-shadow(0 0 3px ${stroke})` } : {}),
      }}
    />
    <EdgeLabelRenderer>
      <button
        type="button"
        data-testid={'edge-' + id}
        className={'nodrag nopan ' + css.edgeLabel}
        data-relation={item.relation}
        data-selected={selected || highlighted || undefined}
        style={{ left: x, top: y }}
        title={item.invariant || item.label || item.relation}
        onClick={() => inspect(id)}
      >
        {item.invariant && <span className={css.warning} aria-label="红线">⚠ </span>}
        {labelText}
      </button>
    </EdgeLabelRenderer>
  </>
}
