import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import {
  IconCheckOutlineRegular,
  IconCloseOutlineRegular,
} from '@deepseek-ai/dsh-client-ui-primitives'
import css from './CadTemplatePicker.module.css'

export interface TitleBlockSlot {
  key: string
  label: string
  index: number
  default: string
}

export interface ParamFieldOption {
  value: string
  label: string
}

export interface ParamFieldDef {
  key: string
  label: string
  type?: 'number' | 'select' | 'text' | 'checkbox'
  default: number | string | boolean
  min?: number
  max?: number
  step?: number
  integer?: boolean
  options?: ParamFieldOption[]
  placeholder?: string
}

export interface CadTemplateItem {
  id: string
  title: string
  short_title: string
  paper: string
  scale: string
  category: string
  summary: string
  default_prompt: string
  master_dxf: string
  spec_file?: string
  title_block_slots?: TitleBlockSlot[]
  param_fields?: ParamFieldDef[]
  preview_url: string
  thumb_url: string
}

interface DirectRenderResult {
  ok: boolean
  id: string
  title: string
  dxf_path: string
  dwg_path: string
  jpg_path: string
  preview_url: string
  dxf_url: string
  dwg_url: string
  entities_created: number
  audit_ok: boolean
  dim_overridden: number
  elapsed_ms: number
  computed_metrics?: Record<string, number | string>
}

const CATALOG_URL = '/agent/assets/cad-templates/14ju/catalog.json'
const drafts = new Map<string, string>()
let cachedCatalog: Promise<readonly CadTemplateItem[]> | null = null

function loadCatalog(): Promise<readonly CadTemplateItem[]> {
  if (!cachedCatalog) {
    cachedCatalog = fetch(CATALOG_URL, { cache: 'no-cache' })
      .then((res) => (res.ok ? res.json() : []))
      .then((data: unknown) => (Array.isArray(data) ? (data as CadTemplateItem[]) : []))
      .catch(() => [])
  }
  return cachedCatalog
}

function todayStr(): string {
  const d = new Date()
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const day = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${day}`
}

export function buildTemplateDirective(tpl: CadTemplateItem, userText: string, taskId?: string): string {
  const hostPath = tpl.master_dxf.replace(/^workspace\//, '')
  const today = todayStr()
  const scaleNum = Number(tpl.scale.split(':')[1]) || 75
  const marginModel = 4 * scaleNum
  const hasRealTask = Boolean(taskId && /^task_[a-zA-Z0-9_-]+$/.test(taskId))
  const outDir = hasRealTask ? `workspace/cad_out/${taskId}/` : 'workspace/cad_out/<后端分配的本会话task_id目录>/'
  const header = [
    `【套用十四局 CAD 模板：${tpl.title}（${tpl.paper} ${tpl.scale}）| 日期：${today} | cad_eval 路径：${tpl.master_dxf} | 宿主工具路径：${hostPath} | 本会话输出目录：${outDir}】`,
    `请直接调用 cad_eval 打开 cad.open("${tpl.master_dxf}", { layout: "Model", auto_rotate: false })（注意路径根差异：cad_eval 必须带 workspace/ 前缀，而 stat_paths/list_dir/read_file 等宿主工具省略 workspace/；不要多次反复翻 cad.dts()，参考母版图层直接一次出图），在一个脚本里完成：`,
    `1) 用 beginEdit().protect({ layers: ["z外框","z内框","图框及标题栏","LOGO_BLUE","LOGO_RED"] }) 锁死十四局图框、标题栏固定网格与红蓝双色电建徽标；`,
    `2) 标题栏可变字段在「图签填写」层（日期填 ${today}，严禁写 1970-01-01），空白引导框在「占位引导」层；修改任何已有说明文字/表项前必须先删除旧实体句柄再重绘，防止双层压字；`,
    `3) 避障排版（强制）：仅对主视图构件/炮孔/锚杆文字标注调 cad.layoutLabels(labels, obstacles, { mode: "boundary", margin: ${marginModel} })（严禁对标题栏「图签填写」或表格单元格调用 mode:"boundary"！），按返回的 placement.pos 与 leader 绘制无交叉折线引线；`,
    `4) 【删图红线】所有 DXF/DWG/JPG 一律只写入本会话专属目录 ${outDir}（新建会话首轮先按后端权限提示的本会话 task_id 目录落盘，严禁写入 cad_out/draft_new/ 或创建 _probe_* 等无法自删的临时文件！）并使用带版本后缀的文件名（如 _r1.dxf/_r2.dxf）；严禁调用 io.list("cad_out") 后批量删除，严禁删除或覆盖公共 cad_out/ 根目录、模板目录或其他会话子目录文件（后端已硬拦截）；`,
    `5) 保存后用 cad.open(outDxf).texts() 检测 bbox 重叠（返回 text_overlaps），确认重叠为 0 后再 doc.saveAs() 转 DWG → cad.render() 出 JPG 预览 → doc.audit() 校验并汇报。`,
  ].join('\n')
  return userText ? `${header}\n具体需求：${userText}` : `${header}\n具体需求：${tpl.default_prompt}`
}

function formatComputedMetrics(metrics?: Record<string, number | string>): string {
  if (!metrics) return ''
  const parts: string[] = []
  if (metrics.net_m2 !== undefined) parts.push(`净空 ${metrics.net_m2}m²`)
  if (metrics.shotcrete_m3_per_m !== undefined) parts.push(`喷砼 ${metrics.shotcrete_m3_per_m}m³/m`)
  if (metrics.bolt_m_per_m !== undefined) parts.push(`锚杆 ${metrics.bolt_m_per_m}m/m`)
  if (metrics.mesh_kg_per_m !== undefined) parts.push(`网片 ${metrics.mesh_kg_per_m}kg/m`)
  if (metrics.total_holes !== undefined) parts.push(`${metrics.total_holes}孔`)
  if (metrics.total_charge_kg !== undefined) parts.push(`总药量 ${metrics.total_charge_kg}kg`)
  if (metrics.powder_factor_kg_m3 !== undefined) parts.push(`单耗 ${metrics.powder_factor_kg_m3}kg/m³`)
  if (metrics.max_delay_label !== undefined && metrics.max_delay_kg !== undefined) {
    parts.push(`最大单段 ${metrics.max_delay_label} ${metrics.max_delay_kg}kg`)
  }
  if (metrics.steel_kg_per_m !== undefined) parts.push(`钢拱架 ${metrics.steel_kg_per_m}kg/m`)
  if (metrics.pipe_m_per_m !== undefined) parts.push(`管棚 ${metrics.pipe_m_per_m}m/m`)
  if (metrics.total_vol_m3 !== undefined) parts.push(`总方量 ${metrics.total_vol_m3}m³`)
  if (metrics.seg_vol_m3 !== undefined) parts.push(`单仓 ${metrics.seg_vol_m3}m³`)
  if (metrics.step_count !== undefined) parts.push(`${metrics.step_count}道工序`)
  if (metrics.gold_master !== undefined) parts.push(`${metrics.gold_master}金母版`)
  if (metrics.blocks_inserted !== undefined) parts.push(`嵌入${metrics.blocks_inserted}真图块`)
  if (metrics.shotcrete_area_err_pct !== undefined) parts.push(`算量误差${metrics.shotcrete_area_err_pct}%`)
  if (metrics.lining_m3_per_m !== undefined) parts.push(`二衬 ${metrics.lining_m3_per_m}m³/m`)
  if (metrics.grout_hole_count !== undefined) parts.push(`灌浆 ${metrics.grout_hole_count}孔/环`)
  if (metrics.grout_m_per_ring !== undefined) parts.push(`钻孔 ${metrics.grout_m_per_ring}m/环`)
  if (metrics.ext_depth_m !== undefined) parts.push(`位移计 ${metrics.ext_depth_m}m`)
  if (metrics.ditch_mm !== undefined) parts.push(`排水沟 ${metrics.ditch_mm}`)
  if (metrics.vent_clear_mm !== undefined) parts.push(`风筒净距 ${metrics.vent_clear_mm}mm`)
  return parts.join(' · ')
}

export function useCadTemplate(key: string) {
  const [catalog, setCatalog] = useState<readonly CadTemplateItem[]>([])
  const [, bump] = useState(0)

  useEffect(() => {
    let alive = true
    loadCatalog().then((items) => {
      if (alive) setCatalog(items)
    })
    return () => {
      alive = false
    }
  }, [])

  const selectedId = drafts.get(key)
  const selected = selectedId ? catalog.find((item) => item.id === selectedId) : undefined

  function choose(id: string | undefined, target = key) {
    if (id) drafts.set(target, id)
    else drafts.delete(target)
    bump((n) => n + 1)
  }

  return {
    catalog,
    selected,
    selectedId,
    choose,
    clear: (target = key) => choose(undefined, target),
  }
}

type TemplateState = ReturnType<typeof useCadTemplate>

const BLUEPRINT_ICON = (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <rect x="2" y="2.5" width="12" height="11" rx="1.5" />
    <line x1="9" y1="10" x2="14" y2="10" />
    <line x1="9" y1="10" x2="9" y2="13.5" />
    <line x1="4" y1="6" x2="10" y2="6" />
    <line x1="4" y1="8.5" x2="7.5" y2="8.5" />
  </svg>
)

const ZOOM_ICON = (
  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <circle cx="7" cy="7" r="4.5" />
    <line x1="10.4" y1="10.4" x2="14" y2="14" />
    <line x1="7" y1="5" x2="7" y2="9" />
    <line x1="5" y1="7" x2="9" y2="7" />
  </svg>
)

export function CadTemplateTag({ tpl, busy }: { tpl: TemplateState; busy: boolean }) {
  if (!tpl.selected) return null
  const item = tpl.selected
  return (
    <div className={css.tagRow} aria-label="已选图纸模板">
      <button
        type="button"
        className={css.tag}
        disabled={busy}
        title={`点击移除模板：${item.title}`}
        aria-label={`移除模板 ${item.title}`}
        onClick={() => tpl.clear()}
      >
        <img className={css.tagThumb} src={item.thumb_url} alt="" />
        <span className={css.tagText}>{item.short_title}</span>
        <span className={css.tagMeta}>{item.paper} · {item.scale}</span>
        <IconCloseOutlineRegular size={12} />
      </button>
    </div>
  )
}

export function CadTemplatePicker({ tpl, busy, taskId }: { tpl: TemplateState; busy: boolean; taskId?: string }) {
  const [open, setOpen] = useState(false)
  const [cat, setCat] = useState('全部')
  const [zoomItem, setZoomItem] = useState<CadTemplateItem>()
  const [showDirectForm, setShowDirectForm] = useState(false)
  const [fields, setFields] = useState<Record<string, string>>({})
  const [params, setParams] = useState<Record<string, string>>({})
  const [rendering, setRendering] = useState(false)
  const [renderError, setRenderError] = useState<string>()
  const [renderResult, setRenderResult] = useState<DirectRenderResult>()
  const [copiedPath, setCopiedPath] = useState(false)
  const anchor = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const categories = ['全部', ...Array.from(new Set(tpl.catalog.map((i) => i.category)))]
  const filtered = cat === '全部' ? tpl.catalog : tpl.catalog.filter((i) => i.category === cat)

  function openZoom(item: CadTemplateItem) {
    const d = new Date()
    const todayCn = `${d.getFullYear()}年${String(d.getMonth() + 1).padStart(2, '0')}月${String(d.getDate()).padStart(2, '0')}日`
    const init: Record<string, string> = {}
    for (const slot of item.title_block_slots ?? []) {
      init[slot.key] = slot.key === 'date' ? todayCn : slot.default
    }
    const initParams: Record<string, string> = {}
    for (const pf of item.param_fields ?? []) {
      initParams[pf.key] = String(pf.default)
    }
    setFields(init)
    setParams(initParams)
    setShowDirectForm(Boolean(item.param_fields?.length))
    setRenderError(undefined)
    setRenderResult(undefined)
    setCopiedPath(false)
    setZoomItem(item)
  }

  async function runDirectRender(item: CadTemplateItem) {
    setRendering(true)
    setRenderError(undefined)
    setCopiedPath(false)
    try {
      const parsedParams: Record<string, number | string | boolean> = {}
      for (const pf of item.param_fields ?? []) {
        const kind = pf.type ?? 'number'
        const raw = params[pf.key] ?? ''
        if (kind === 'checkbox') {
          parsedParams[pf.key] = raw === 'true'
          continue
        }
        const trimmed = raw.trim()
        if (!trimmed) continue
        if (kind === 'select' || kind === 'text') {
          parsedParams[pf.key] = trimmed
          continue
        }
        const n = Number(trimmed)
        if (!Number.isFinite(n)) {
          setRenderError(`${pf.label} 必须是数字`)
          return
        }
        parsedParams[pf.key] = pf.integer ? Math.round(n) : n
      }
      // Only forward title-block fields explicitly edited by the user (and never `<<...>>`
      // placeholders) so dynamic parametric titles/scales are never clobbered by stale defaults.
      const changedFields: Record<string, string> = {}
      for (const slot of item.title_block_slots ?? []) {
        const val = (fields[slot.key] ?? '').trim()
        if (!val || val.includes('<<')) continue
        if (val !== slot.default) changedFields[slot.key] = val
      }
      const res = await fetch('/agent/cad-templates/render', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: item.id,
          fields: changedFields,
          params: parsedParams,
          task_id: taskId && /^task_[a-zA-Z0-9_-]+$/.test(taskId) ? taskId : undefined,
        }),
      })
      const data = await res.json().catch(() => null)
      if (!res.ok || !data?.ok) {
        setRenderError(data?.message || `直出失败 (HTTP ${res.status})`)
        return
      }
      setRenderResult(data as DirectRenderResult)
    } catch (err) {
      setRenderError(err instanceof Error ? err.message : '网络请求失败')
    } finally {
      setRendering(false)
    }
  }

  useLayoutEffect(() => {
    if (!open) return
    function position() {
      const rect = anchor.current?.getBoundingClientRect()
      const el = panel.current
      if (!rect || !el) return
      const above = rect.top - 18
      const below = window.innerHeight - rect.bottom - 18
      const up = above >= 280 || above >= below
      const space = up ? above : below
      Object.assign(el.style, {
        left: Math.max(10, Math.min(rect.left, window.innerWidth - el.offsetWidth - 10)) + 'px',
        bottom: up ? window.innerHeight - rect.top + 8 + 'px' : 'auto',
        top: up ? 'auto' : rect.bottom + 8 + 'px',
        maxHeight: Math.max(160, space) + 'px',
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
    if (!open && !zoomItem) return
    function outside(e: PointerEvent) {
      if (zoomItem) return
      if (!anchor.current?.contains(e.target as Node) && !panel.current?.contains(e.target as Node)) {
        setOpen(false)
      }
    }
    function escape(e: KeyboardEvent) {
      if (e.key !== 'Escape' || e.isComposing) return
      if (zoomItem) setZoomItem(undefined)
      else {
        setOpen(false)
        anchor.current?.focus()
      }
    }
    document.addEventListener('pointerdown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('pointerdown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [open, zoomItem])

  if (!tpl.catalog.length) return null

  return (
    <>
      <button
        type="button"
        ref={anchor}
        className={css.trigger}
        disabled={busy}
        data-active={Boolean(tpl.selected)}
        aria-label="十四局图纸模板"
        aria-expanded={open}
        aria-haspopup="dialog"
        title={busy ? '本轮结束后可切换图纸模板' : '选择十四局 CAD 图纸模板'}
        onClick={() => setOpen((v) => !v)}
      >
        {BLUEPRINT_ICON}
        <span>{tpl.selected ? '模板 1' : '模板'}</span>
      </button>

      {open && !busy && createPortal(
        <div className={css.popup} role="dialog" aria-label="十四局 CAD 图纸模板" ref={panel}>
          <div className={css.head}>
            <strong>十四局图纸模板</strong>
            <span className={css.count}>{tpl.catalog.length} 套</span>
            <button type="button" className={css.closeBtn} aria-label="关闭模板选择" onClick={() => setOpen(false)}>
              <IconCloseOutlineRegular size={15} />
            </button>
          </div>

          <div className={css.cats} role="tablist" aria-label="模板分类">
            {categories.map((c) => (
              <button
                key={c}
                type="button"
                role="tab"
                aria-selected={cat === c}
                className={css.catBtn}
                onClick={() => setCat(c)}
              >
                {c}
              </button>
            ))}
          </div>

          <div className={css.grid}>
            {filtered.map((item) => {
              const active = tpl.selectedId === item.id
              return (
                <div key={item.id} className={css.card} data-selected={active}>
                  <button
                    type="button"
                    className={css.cardBtn}
                    aria-pressed={active}
                    title={item.summary}
                    onClick={() => {
                      tpl.choose(active ? undefined : item.id)
                      setOpen(false)
                    }}
                  >
                    <span className={css.thumbWrap}>
                      <img src={item.thumb_url} alt={item.title} loading="lazy" />
                      {active && (
                        <span className={css.badgeCheck} aria-hidden>
                          <IconCheckOutlineRegular size={12} />
                        </span>
                      )}
                    </span>
                    <span className={css.cardTitle}>{item.short_title}</span>
                    <span className={css.cardMeta}>{item.paper} · {item.scale} · {item.category}</span>
                  </button>
                  <button
                    type="button"
                    className={css.zoomBtn}
                    aria-label={`放大预览 ${item.title}`}
                    title="放大预览 / 一键直出"
                    onClick={(e) => {
                      e.stopPropagation()
                      openZoom(item)
                    }}
                  >
                    {ZOOM_ICON}
                  </button>
                </div>
              )
            })}
          </div>

          <div className={css.foot}>
            <span className={css.hint}>发送时自动附带母版路径与图框保护指令</span>
            {tpl.selected && (
              <button
                type="button"
                className={css.clearBtn}
                onClick={() => {
                  tpl.clear()
                  setOpen(false)
                }}
              >
                不套用
              </button>
            )}
          </div>
        </div>,
        document.body,
      )}

      {zoomItem && createPortal(
        <div
          className={css.lightbox}
          role="dialog"
          aria-label={`预览 ${zoomItem.title}`}
          onClick={() => setZoomItem(undefined)}
        >
          <div className={css.lightboxBox} onClick={(e) => e.stopPropagation()}>
            <div className={css.lightboxHead}>
              <strong>{zoomItem.title}</strong>
              <span className={css.count}>{zoomItem.paper} · {zoomItem.scale}</span>
              {zoomItem.title_block_slots?.length ? (
                <button
                  type="button"
                  className={css.directToggleBtn}
                  disabled={rendering}
                  onClick={() => {
                    setShowDirectForm((v) => !v)
                    setRenderError(undefined)
                  }}
                >
                  {showDirectForm ? '收起图签' : '免AI直出 (<1s)'}
                </button>
              ) : null}
              <button
                type="button"
                className={css.useBtn}
                onClick={() => {
                  tpl.choose(zoomItem.id)
                  setZoomItem(undefined)
                  setOpen(false)
                }}
              >
                带入对话让AI改
              </button>
              <button type="button" className={css.closeBtn} aria-label="关闭大图预览" onClick={() => setZoomItem(undefined)}>
                <IconCloseOutlineRegular size={16} />
              </button>
            </div>
            {showDirectForm && zoomItem.title_block_slots?.length ? (
              <form
                className={css.directForm}
                onSubmit={(e) => {
                  e.preventDefault()
                  void runDirectRender(zoomItem)
                }}
              >
                {zoomItem.param_fields?.length ? (
                  <div className={css.paramSection}>
                    <div className={css.paramTitle}>工程直出参数（纯 Rust 实算，约 0.2s）</div>
                    <div className={css.paramGrid}>
                      {zoomItem.param_fields.map((pf) => {
                        const kind = pf.type ?? 'number'
                        if (kind === 'select') {
                          return (
                            <label key={pf.key} className={css.directField}>
                              <span>{pf.label}</span>
                              <select
                                value={params[pf.key] ?? String(pf.default)}
                                onChange={(e) => setParams((prev) => ({ ...prev, [pf.key]: e.target.value }))}
                              >
                                {(pf.options ?? []).map((opt) => (
                                  <option key={opt.value} value={opt.value}>{opt.label}</option>
                                ))}
                              </select>
                            </label>
                          )
                        }
                        if (kind === 'checkbox') {
                          return (
                            <label key={pf.key} className={css.directCheck}>
                              <input
                                type="checkbox"
                                checked={(params[pf.key] ?? String(pf.default)) === 'true'}
                                onChange={(e) => setParams((prev) => ({ ...prev, [pf.key]: e.target.checked ? 'true' : 'false' }))}
                              />
                              <span>{pf.label}</span>
                            </label>
                          )
                        }
                        if (kind === 'text') {
                          return (
                            <label key={pf.key} className={`${css.directField} ${css.directWide}`}>
                              <span>{pf.label}</span>
                              <input
                                type="text"
                                placeholder={pf.placeholder}
                                value={params[pf.key] ?? ''}
                                maxLength={220}
                                onChange={(e) => setParams((prev) => ({ ...prev, [pf.key]: e.target.value }))}
                              />
                            </label>
                          )
                        }
                        return (
                          <label key={pf.key} className={css.directField}>
                            <span>{pf.label}</span>
                            <input
                              type="number"
                              min={pf.min}
                              max={pf.max}
                              step={pf.step}
                              value={params[pf.key] ?? ''}
                              onChange={(e) => setParams((prev) => ({ ...prev, [pf.key]: e.target.value }))}
                            />
                          </label>
                        )
                      })}
                    </div>
                  </div>
                ) : null}
                <div className={css.directGrid}>
                  {zoomItem.title_block_slots.map((slot) => (
                    <label key={slot.key} className={css.directField}>
                      <span>{slot.label}</span>
                      <input
                        type="text"
                        value={fields[slot.key] ?? ''}
                        maxLength={80}
                        onChange={(e) => setFields((prev) => ({ ...prev, [slot.key]: e.target.value }))}
                      />
                    </label>
                  ))}
                </div>
                <div className={css.directActions}>
                  <button type="submit" className={css.useBtn} disabled={rendering}>
                    {rendering ? '正在纯Rust直出…' : '一键直出 DXF + DWG'}
                  </button>
                  {renderError && <span className={css.directErr}>{renderError}</span>}
                </div>
              </form>
            ) : null}
            {renderResult && (
              <div className={css.directOk}>
                <span>
                  已直出 · <strong>{renderResult.elapsed_ms}ms</strong> · {renderResult.entities_created} 实体 ·{' '}
                  {renderResult.audit_ok ? 'audit 通过' : 'audit 待查'} · 覆写 {renderResult.dim_overridden}
                  {renderResult.computed_metrics ? ` · ${formatComputedMetrics(renderResult.computed_metrics)}` : ''}
                </span>
                <div className={css.directLinks}>
                  <a href={renderResult.dwg_url} download>下载 DWG</a>
                  <a href={renderResult.dxf_url} download>下载 DXF</a>
                  <button
                    type="button"
                    className={css.copyBtn}
                    onClick={() => {
                      void navigator.clipboard?.writeText(renderResult.dwg_path)
                      setCopiedPath(true)
                    }}
                  >
                    {copiedPath ? '已复制路径' : '复制路径'}
                  </button>
                </div>
              </div>
            )}
            <img
              className={css.lightboxImg}
              src={renderResult ? `${renderResult.preview_url}?t=${renderResult.elapsed_ms}` : zoomItem.preview_url}
              alt={zoomItem.title}
            />
            <p className={css.lightboxDesc}>
              {renderResult ? `输出文件：${renderResult.dwg_path} / ${renderResult.dxf_path}` : zoomItem.summary}
            </p>
          </div>
        </div>,
        document.body,
      )}
    </>
  )
}
