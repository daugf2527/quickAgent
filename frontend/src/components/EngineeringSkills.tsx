import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import {
  IconSparkleRegular, IconCheckOutlineRegular, IconChevronLeftOutlineRegular, IconCloseOutlineRegular,
  IconSearchOutlineRegular, IconPinOutlineRegular, IconPinFillRegular, IconInfoOutlineRegular,
  IconSettingsOutlineRegular, MarkdownText,
} from '@deepseek-ai/dsh-client-ui-primitives'
import { markdownLabels } from '../dsh/markdown-labels.ts'
import { t } from '../i18n.ts'
import type { EngineeringSkill } from '../api.ts'
import { groupSkills, readIds, saveIds, toggleId } from '../engineeringSkills.ts'
import css from './EngineeringSkills.module.css'

const drafts = new Map<string, readonly string[]>()

export function useEngineeringSkills(key: string) {
  const [catalog, setCatalog] = useState<readonly EngineeringSkill[]>([])
  const [disabled, setDisabled] = useState(() => readIds('disabled'))
  const [, update] = useState(0)
  const selected = (drafts.get(key) ?? []).filter(id => !disabled.includes(id))
  function choose(ids: readonly string[], target = key) {
    if (ids.length) drafts.set(target, ids)
    else drafts.delete(target)
    update(n => n + 1)
  }
  function toggleEnabled(id: string) {
    const next = toggleId(disabled, id)
    if (next.includes(id)) {
      for (const [k, ids] of drafts) if (ids.includes(id)) choose(ids.filter(x => x !== id), k)
    }
    saveIds('disabled', next)
    setDisabled(next)
  }
  return { catalog, setCatalog, selected, disabled, choose, toggleEnabled, toggle: (id: string) => choose(toggleId(selected, id)) }
}

type Skills = ReturnType<typeof useEngineeringSkills>

export function SkillTags({skills, busy}: {skills: Skills; busy: boolean}) {
  if (!skills.selected.length) return null
  return <div className={css.tags} aria-label="本轮技能">
    {skills.selected.map(id => {
      const title = skills.catalog.find(s => s.id === id)?.title ?? id
      return <button key={id} type="button" disabled={busy} onClick={() => skills.toggle(id)} aria-label={'移除' + title}>
        <IconSparkleRegular size={14}/>{title}<IconCloseOutlineRegular size={12}/>
      </button>
    })}
  </div>
}

export function SkillPicker({skills, busy}: {skills: Skills; busy: boolean}) {
  const {catalog, selected, disabled, choose, toggle, toggleEnabled} = skills
  const [favorites, setFavorites] = useState(() => readIds('favorites'))
  const [open, setOpen] = useState(false)
  const [manage, setManage] = useState(false)
  const [detail, setDetail] = useState<EngineeringSkill>()
  const [query, setQuery] = useState('')
  const anchor = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const search = useRef<HTMLInputElement>(null)
  const groups = groupSkills(catalog, query, favorites, disabled, manage)

  useLayoutEffect(() => {
    if (!open) return
    function position() {
      const rect = anchor.current?.getBoundingClientRect()
      const el = panel.current
      if (!rect || !el) return
      const above = rect.top - 18
      const below = window.innerHeight - rect.bottom - 18
      const up = above >= 270 || above >= below
      const space = up ? above : below
      Object.assign(el.style, {
        left: Math.max(10, Math.min(rect.left, window.innerWidth - el.offsetWidth - 10)) + 'px',
        bottom: up ? window.innerHeight - rect.top + 8 + 'px' : 'auto',
        top: up ? 'auto' : rect.bottom + 8 + 'px',
        maxHeight: Math.max(100, space) + 'px',
      })
    }
    position()
    const observer = new ResizeObserver(position)
    const card = anchor.current?.closest('[data-composer-card]')
    if (card) observer.observe(card)
    window.addEventListener('resize', position)
    window.addEventListener('scroll', position, true)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', position)
      window.removeEventListener('scroll', position, true)
    }
  }, [open])

  useEffect(() => {
    if (!open) return
    function outside(e: PointerEvent) {
      if (!anchor.current?.contains(e.target as Node) && !panel.current?.contains(e.target as Node)) setOpen(false)
    }
    function escape(e: KeyboardEvent) {
      if (e.key !== 'Escape' || e.isComposing) return
      if (detail) setDetail(undefined)
      else { setOpen(false); anchor.current?.focus() }
    }
    document.addEventListener('pointerdown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('pointerdown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [open, detail])

  if (!catalog.length) return null
  return <>
    <button type="button" ref={anchor} className={css.trigger} disabled={busy} aria-label="技能" aria-expanded={open}
      aria-haspopup="dialog" title={busy ? '本轮结束后可选择技能' : '选择工程技能'}
      onClick={() => { setManage(false); setQuery(''); setDetail(undefined); setOpen(!open) }}>
      <IconSparkleRegular size={16}/>技能{selected.length > 0 && ' ' + selected.length}
    </button>
    {open && !busy && createPortal(<div className={css.popup} role="dialog" aria-label="工程技能" ref={panel}>
      <div className={css.head}>
        {detail && <button type="button" aria-label="返回技能列表" onClick={() => setDetail(undefined)}><IconChevronLeftOutlineRegular size={16}/></button>}
        <strong>{detail?.title ?? (manage ? '管理技能' : '工程技能')}</strong>
        {!detail && <button type="button" onClick={() => setManage(!manage)}><IconSettingsOutlineRegular size={15}/>{manage ? '完成' : '管理'}</button>}
        <button type="button" aria-label="关闭技能菜单" onClick={() => setOpen(false)}><IconCloseOutlineRegular size={15}/></button>
      </div>
      {detail ? <div className={css.body}><MarkdownText text={detail.body.replace(/^---[\s\S]*?\n---\s*/, '')} labels={markdownLabels(t)}/></div> : <>
        <label className={css.search}>
          <IconSearchOutlineRegular size={16}/>
          <input ref={search} type="search" aria-label="搜索技能" placeholder="搜索技能或业务关键词" value={query} onChange={e => setQuery(e.target.value)}
            onKeyDown={e => {
              const match = groups[0]?.[1][0]
              if (e.key === 'Enter' && !e.nativeEvent.isComposing && !manage && match) { toggle(match.id); setQuery('') }
            }}/>
        </label>
        {!manage && <button type="button" className={css.auto} aria-pressed={!selected.length} onClick={() => choose([])}>
          <IconSparkleRegular size={16}/>AI 自动选择<span>{selected.length ? '本轮已选 ' + selected.length + ' 项' : <IconCheckOutlineRegular size={16}/>}</span>
        </button>}
        <div className={css.list} key={query + manage}>
          {groups.map(([group, items]) => <section key={group}>
            <h4>{group}</h4>
            {items.map(sk => {
              const favorite = favorites.includes(sk.id)
              const active = !disabled.includes(sk.id)
              const checked = selected.includes(sk.id)
              return <div key={sk.id} className={css.row} data-selected={!manage && checked}>
                {manage ? <label className={css.main}><input type="checkbox" checked={active} onChange={() => toggleEnabled(sk.id)}/>{sk.title}</label>
                  : <button type="button" className={css.main} aria-pressed={checked} aria-label={sk.title} onClick={() => toggle(sk.id)}>
                    <span className={css.check}>{checked && <IconCheckOutlineRegular size={13}/>}</span>
                    <span>{sk.title}<small>{sk.description}</small></span>
                  </button>}
                <button type="button" aria-label={(favorite ? '取消收藏' : '收藏') + sk.title} aria-pressed={favorite} title={favorite ? '取消收藏' : '收藏'}
                  onClick={() => { const next = toggleId(favorites, sk.id); setFavorites(next); saveIds('favorites', next) }}>
                  {favorite ? <IconPinFillRegular size={15}/> : <IconPinOutlineRegular size={15}/>}
                </button>
                <button type="button" aria-label={'查看' + sk.title} title="查看技能内容" onClick={() => setDetail(sk)}><IconInfoOutlineRegular size={16}/></button>
              </div>
            })}
          </section>)}
          {!groups.length && <p>{query ? '未找到匹配的技能' : '暂无启用的技能'}</p>}
        </div>
      </>}
    </div>, document.body)}
  </>
}
