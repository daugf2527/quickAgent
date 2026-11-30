import { memo, useLayoutEffect } from 'react'
import { Handle, Position, useUpdateNodeInternals, type Node, type NodeProps } from '@xyflow/react'
import { entityLabels, kindColors, type Entity, type EntityStatus, type Port, type PropertyKind } from './types.ts'
import css from './style.module.css'

export type Card = Node<{
  entity: Entity
  status?: EntityStatus | undefined
  focusedPort?: string | undefined
  references: number
  inspect: (entity: string, port?: string) => void
  addPort?: ((entity: string) => void) | undefined
  openModule?: ((namespace: string) => void) | undefined
  impact: (entity: string) => void
}, 'blueprint'>

const badges: Record<Port['kind'], string> = {
  event: 'EVT',
  method: 'FN',
  route: 'API',
  tool: 'TOOL',
  query: 'DB',
  mutation: 'DB',
  state: 'STATE',
  guard: 'GUARD',
}

const propBadges: Record<PropertyKind, string> = {
  file: 'FILE',
  symbol: 'SYM',
  config: 'CFG',
  env: 'ENV',
  rule: 'RULE',
  class_ref: 'REF',
}

export const BlueprintNode = memo(function BlueprintNode({ id, data, selected }: NodeProps<Card>) {
  const { entity, status, references } = data
  const updateInternals = useUpdateNodeInternals()
  const props = entity.properties ?? []
  const isJsClass = entity.source_kind === 'js'
  const portShape = props.map(p => p.id + ':' + p.kind).join(',') + '|' + entity.ports.map(p => p.id + ':' + p.direction).join(',')
  useLayoutEffect(() => { updateInternals(id) }, [id, portShape, updateInternals])

  return (
    <article
      className={css.card}
      data-selected={selected || undefined}
      data-js-class={isJsClass || undefined}
      data-testid={'node-' + id}
    >
      {/* UE Blueprint Header Bar with Class-level Target Pin & Extends Source Pin */}
      <header className={css.nodeHead} style={{ borderTopColor: isJsClass ? '#8b5cf6' : kindColors[entity.kind] }}>
        <Handle
          className={css.classPinIn}
          type="target"
          id="in:__class__"
          position={Position.Left}
          title="被继承 / 被组合引用引脚"
        />
        <span className={css.ueNodeIcon} aria-hidden="true" style={{ color: isJsClass ? '#8b5cf6' : kindColors[entity.kind] }}>
          {isJsClass ? '◈' : '◆'}
        </span>
        <div className={css.nodeTitleStack}>
          {entity.namespace && (
            <span className={css.nodeNamespace} title={`命名空间：${entity.namespace}`}>
              {entity.namespace}
            </span>
          )}
          <strong title={(entity.namespace ? entity.namespace + '.' : '') + entity.name}>
            {entity.name}
          </strong>
        </div>
        {isJsClass && <span className={css.jsBadge} title="可执行 JS 蓝图类 (run_js 中挂载于 BP)">JS</span>}
        {entity.traits.length > 0 && !isJsClass && (
          <span className={css.traits} title={entity.traits.join(' · ')}>{entity.traits.slice(0, 2).join(' · ')}</span>
        )}
        {status?.file_modified && <i className={css.statusDot} data-status="drifted" title="关联源码自上次同步后有改动" />}
        {isJsClass && entity.namespace && data.openModule ? (
          <button
            type="button"
            className={'nodrag ' + css.codePinBtn}
            title={`编辑 ${entity.namespace} 的纯 JS 源码`}
            onClick={event => { event.stopPropagation(); data.openModule?.(entity.namespace!) }}
          >
            &lt;/&gt;
          </button>
        ) : (
          <button
            type="button"
            className={'nodrag ' + css.refCount}
            title="查看跨画布引用"
            aria-label={'跨画布引用 ' + references}
            onClick={event => { event.stopPropagation(); data.impact(id) }}
          >
            {references}
          </button>
        )}
        <Handle
          className={css.extendsPinOut}
          type="source"
          id="out:__extends__"
          position={Position.Right}
          title="拖线到基类建立 extends 继承关系"
        />
      </header>

      <div className={css.nodeSub}>
        {entity.extends && (
          <span className={css.extendsHint} title={`extends ${entity.extends}`}>
            extends <code>{entity.extends}</code>
          </span>
        )}
        {entity.file_path && <code title={entity.file_path}>{entity.file_path}</code>}
        <span title={entity.summary}>{entity.summary || (isJsClass ? '可执行蓝图类' : entityLabels[entity.kind])}</span>
      </div>

      {/* Properties & UE Object/ClassRef Composition Pins */}
      {props.length > 0 && (
        <div className={css.propsSection} aria-label="类属性与组合引用">
          {props.map(prop => {
            const propAnchor = status?.properties?.[prop.id]
            const isRef = prop.kind === 'class_ref'
            return (
              <div key={prop.id} className={css.propWrap}>
                <button
                  type="button"
                  className={'nodrag ' + css.propRow}
                  title={`${prop.name}: ${prop.value}${prop.summary ? '\n' + prop.summary : ''}`}
                  onClick={event => { event.stopPropagation(); data.inspect(id) }}
                >
                  <small className={css.propTag} data-kind={prop.kind}>{propBadges[prop.kind]}</small>
                  <span className={css.propName}>{prop.name}</span>
                  <code className={css.propVal}>{prop.value}</code>
                  {propAnchor && propAnchor.status !== 'ok' && (
                    <i className={css.statusDot} data-status={propAnchor.status} title={propAnchor.status} />
                  )}
                </button>
                {isRef && (
                  <Handle
                    className={css.refPinOut}
                    type="source"
                    id={'out:prop:' + prop.name}
                    position={Position.Right}
                    title={`属性组合引用 ${prop.name} -> ${prop.value}`}
                  />
                )}
              </div>
            )
          })}
        </div>
      )}

      {/* Methods & UE Exec Flow Pins */}
      <div className={css.ports}>
        {entity.ports.map(port => {
          const anchor = status?.ports[port.id]
          const readsHint = port.reads?.length ? ` · 读 ${port.reads.join(', ')}` : ''
          return (
            <div key={port.id} className={css.port} data-active={data.focusedPort === port.id || undefined}>
              {port.direction !== 'out' && (
                <Handle
                  className={css.execPin}
                  type="target"
                  id={'in:' + port.id}
                  position={Position.Left}
                  title={`方法入口引脚 ${port.id}`}
                />
              )}
              <button
                type="button"
                className={'nodrag ' + css.portButton}
                onClick={event => { event.stopPropagation(); data.inspect(id, port.id) }}
                title={(port.summary || port.name) + readsHint}
              >
                <small>{badges[port.kind]}</small>
                <span>{port.name}</span>
                {port.symbol && port.symbol !== port.name && <code>{port.symbol}</code>}
                {anchor && (
                  <i className={css.statusDot} data-status={anchor.status} aria-label={anchor.status} title={anchor.status} />
                )}
              </button>
              {port.direction !== 'in' && (
                <Handle
                  className={css.execPin}
                  type="source"
                  id={'out:' + port.id}
                  position={Position.Right}
                  title={`方法调用输出引脚 ${port.id}`}
                />
              )}
            </div>
          )
        })}
      </div>

      {data.addPort && (
        <button type="button" className={'nodrag ' + css.addPort} onClick={event => { event.stopPropagation(); data.addPort?.(id) }}>
          + 添加方法端口
        </button>
      )}
    </article>
  )
})
