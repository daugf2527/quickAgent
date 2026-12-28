import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import clsx from 'clsx'
import { RiskConfirmation } from '@deepseek-ai/dsh-client-ui-primitives'
import type { PermissionMode } from '../api.ts'
import codexCss from './CodexComposer.module.css'

import { UiIcon } from './UiIcon.tsx'

const FULL_ACCESS_ICON = <UiIcon name="Bolt" size={14} />
const ASK_ICON = <UiIcon name="ShieldAsk" size={14} />
const AUTO_REVIEW_ICON = <UiIcon name="ShieldCheck" size={14} />
const WORKSPACE_WRITE_ICON = AUTO_REVIEW_ICON
const READ_ONLY_ICON = AUTO_REVIEW_ICON
const CHECK_ICON = (
  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polyline points="20 6 9 17 4 12" />
  </svg>
)

const CHEVRON_ICON = <UiIcon name="ChevronDown" size={11} />
const LABELS: Readonly<Record<PermissionMode, string>> = {
  read_only: '仅可查看',
  workspace_write: '工作区内修改',
  ask: '执行前询问',
  auto_review: '自动审批',
  full_access: '完全权限',
}

function modeIcon(mode: PermissionMode) {
  switch (mode) {
    case 'full_access': return FULL_ACCESS_ICON
    case 'ask': return ASK_ICON
    case 'auto_review': return AUTO_REVIEW_ICON
    case 'workspace_write': return WORKSPACE_WRITE_ICON
    case 'read_only': return READ_ONLY_ICON
  }
}

const POPOVER_WIDTH = 350

/**
 * Interactive permission-mode pill + popover + full-access confirmation dialog,
 * matching the main Composer's picker while clamping safely inside the viewport
 * when docked near the right edge of the window.
 */
export function PermissionPicker({
  mode,
  disabled = false,
  className,
  onSelect,
}: {
  mode: PermissionMode
  disabled?: boolean | undefined
  className?: string | undefined
  onSelect: (mode: PermissionMode) => void
}) {
  const [menuOpen, setMenuOpen] = useState(false)
  const [menuPos, setMenuPos] = useState<{ top?: number; bottom?: number; left: number }>({ left: 16 })
  const [showRiskConfirm, setShowRiskConfirm] = useState(false)
  const [riskAcknowledged, setRiskAcknowledged] = useState(false)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const menuRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!menuOpen) return
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null
      if (target !== null && !triggerRef.current?.contains(target) && !menuRef.current?.contains(target)) {
        setMenuOpen(false)
      }
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setMenuOpen(false)
    }
    document.addEventListener('pointerdown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [menuOpen])

  const toggleMenu = () => {
    if (disabled) return
    if (menuOpen) {
      setMenuOpen(false)
      return
    }
    const rect = triggerRef.current?.getBoundingClientRect()
    if (rect !== undefined) {
      const maxLeft = Math.max(16, window.innerWidth - POPOVER_WIDTH - 16)
      const left = Math.max(16, Math.min(rect.left, maxLeft))
      if (rect.top > 320) {
        setMenuPos({ bottom: window.innerHeight - rect.top + 8, left })
      } else {
        setMenuPos({ top: rect.bottom + 8, left })
      }
    }
    setMenuOpen(true)
  }

  const handleSelect = (next: PermissionMode) => {
    setMenuOpen(false)
    if (next === 'full_access' && mode !== 'full_access') {
      setRiskAcknowledged(false)
      setShowRiskConfirm(true)
      return
    }
    onSelect(next)
  }

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        disabled={disabled}
        className={clsx(
          codexCss.permPill,
          mode === 'auto_review' || mode === 'workspace_write' || mode === 'read_only' ? codexCss.permPillNeutral : undefined,
          mode === 'ask' && codexCss.permPillSafe,
          mode === 'full_access' && codexCss.permPillDanger,
          className,
        )}
        onClick={toggleMenu}
        title="切换工作区操作权限"
        aria-haspopup="dialog"
        aria-expanded={menuOpen}
      >
        {modeIcon(mode)}
        <span>{LABELS[mode]}</span>
        {CHEVRON_ICON}
      </button>

      {menuOpen && createPortal(
        <div
          ref={menuRef}
          className={codexCss.permPopover}
          style={{ top: menuPos.top, bottom: menuPos.bottom, left: menuPos.left }}
          role="dialog"
          aria-label="工作区操作权限"
        >
          <div className={codexCss.permPopoverHeader}>
            <span className={codexCss.permPopoverTitle}>工作区操作权限</span>
          </div>

          <div className={codexCss.permOptionList}>
            <button type="button" className={codexCss.permOptionItem} onClick={() => handleSelect('ask')}>
              <span className={codexCss.permOptionIcon}>{ASK_ICON}</span>
              <div className={codexCss.permOptionBody}>
                <span className={codexCss.permOptionTitle}>执行前询问</span>
                <span className={codexCss.permOptionDesc}>运行命令、访问跨项目目录或打开浏览器前先询问；敏感凭据与宿主保护规则始终生效。</span>
              </div>
              {mode === 'ask' && <span className={codexCss.permOptionCheck}>{CHECK_ICON}</span>}
            </button>

            <button type="button" className={codexCss.permOptionItem} onClick={() => handleSelect('auto_review')}>
              <span className={codexCss.permOptionIcon}>{AUTO_REVIEW_ICON}</span>
              <div className={codexCss.permOptionBody}>
                <span className={codexCss.permOptionTitle}>自动审批</span>
                <span className={codexCss.permOptionDesc}>需要确认的操作先由 AI 对照你的要求审查：明确该做的直接放行，明确不该做的拒绝，拿不准时再问你。</span>
              </div>
              {mode === 'auto_review' && <span className={codexCss.permOptionCheck}>{CHECK_ICON}</span>}
            </button>

            <button type="button" className={codexCss.permOptionItem} onClick={() => handleSelect('full_access')}>
              <span className={clsx(codexCss.permOptionIcon, codexCss.permOptionIconWarn)}>{FULL_ACCESS_ICON}</span>
              <div className={codexCss.permOptionBody}>
                <span className={codexCss.permOptionTitle}>完全权限</span>
                <span className={codexCss.permOptionDesc}>不再询问，agent 自己运行命令和浏览器。适合说完就交给它、不想被打断的时候</span>
              </div>
              {mode === 'full_access' && <span className={codexCss.permOptionCheck}>{CHECK_ICON}</span>}
            </button>
          </div>
        </div>,
        document.body,
      )}

      {showRiskConfirm && (
        <RiskConfirmation
          open={showRiskConfirm}
          title="切换到完全权限？"
          description="之后 agent 会直接运行命令、打开浏览器，不再逐条询问。命令以你的系统账户运行；敏感凭据与宿主保护规则仍然生效。只需要确认这一次。"
          acknowledgeLabel="我了解，之后不用再问"
          cancelLabel="取消"
          closeLabel="关闭"
          confirmLabel="切换"
          acknowledged={riskAcknowledged}
          onAcknowledgedChange={setRiskAcknowledged}
          onCancel={() => {
            setShowRiskConfirm(false)
            setRiskAcknowledged(false)
          }}
          onConfirm={() => {
            setShowRiskConfirm(false)
            setRiskAcknowledged(false)
            onSelect('full_access')
          }}
        />
      )}
    </>
  )
}
