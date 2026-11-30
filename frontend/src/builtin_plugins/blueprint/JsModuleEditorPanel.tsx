import { Suspense, lazy, useState } from 'react'
import type { ParsedJsModule } from './types.ts'
import css from './style.module.css'

const CodeFileEditor = lazy(() => import('../../components/CodeFileEditor.tsx'))

const DEFAULT_TEMPLATE = `// 可执行 JS 蓝图类模块（在 run_js 中自动挂载到 BP.<namespace>.<Class>）
// - 用 extends 抽取公共基类
// - 用类属性 (ev = new SubClass()) 表达聚合/组合关系
// - 编写跨类串联方法，在 run_js 中一键执行并返回实时信息

export class ExampleService {
  static anchors = ['src/main.ts'];
  static rules = ['关键红线说明'];

  inspect() {
    return { ready: true, anchors: ExampleService.anchors };
  }
}
`

export function JsModuleEditorPanel({
  module,
  isNew,
  dark,
  busy,
  onSave,
  onDelete,
  onBackToKg,
}: {
  readonly module?: ParsedJsModule | undefined
  readonly isNew?: boolean | undefined
  readonly dark: boolean
  readonly busy: boolean
  readonly onSave: (namespace: string, code: string) => Promise<void>
  readonly onDelete?: ((namespace: string) => void) | undefined
  readonly onBackToKg: () => void
}) {
  const [namespace, setNamespace] = useState(module?.namespace ?? '')
  const [code, setCode] = useState(module?.code ?? DEFAULT_TEMPLATE)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [savedTip, setSavedTip] = useState(false)

  const dirty = isNew ? true : code !== (module?.code ?? '')

  const handleSave = async () => {
    const ns = namespace.trim()
    if (!ns) {
      setError('请先填写命名空间（如 xiaomi.eco 或 web.server）')
      return
    }
    setSaving(true)
    setError('')
    try {
      await onSave(ns, code)
      setSavedTip(true)
      window.setTimeout(() => setSavedTip(false), 2000)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className={css.moduleEditorPane} data-testid="blueprint-js-module-editor">
      <div className={css.moduleEditorHeader}>
        <button type="button" className={css.secondaryBtn} onClick={onBackToKg}>
          ← 返回 UE 知识图谱
        </button>
        <div className={css.moduleNsField}>
          <span>命名空间</span>
          <input
            value={namespace}
            disabled={!isNew}
            placeholder="例如：xiaomi.eco 或 web.server"
            onChange={e => setNamespace(e.target.value)}
          />
          {module?.rel_file && <code className={css.moduleFilePath}>.quickagent/blueprint/modules/{module.rel_file}</code>}
        </div>
        <div className={css.moduleHeaderActions}>
          {savedTip && <span className={css.savedPill}>✓ 已校验并刷新图谱</span>}
          <button
            type="button"
            className={css.primary}
            disabled={busy || saving || (!dirty && !isNew)}
            onClick={() => void handleSave()}
          >
            {saving ? 'SWC 校验保存中…' : '保存并刷新图谱 (Ctrl+S)'}
          </button>
          {!isNew && module && onDelete && (
            <button
              type="button"
              className={`${css.subtleButton} ${css.warning}`}
              disabled={busy || saving}
              onClick={() => onDelete(module.namespace)}
            >
              删除模块
            </button>
          )}
        </div>
      </div>

      {error && (
        <div className={css.error} role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setError('')}>×</button>
        </div>
      )}

      <div className={css.moduleEditorBody}>
        <Suspense fallback={<p className={css.notice}>正在加载 JS 编辑器…</p>}>
          <CodeFileEditor
            key={module?.namespace ?? 'new-module'}
            value={code}
            filename={(namespace.trim() || 'module') + '.js'}
            theme={dark ? 'dark' : 'light'}
            readOnly={false}
            dirty={dirty}
            saveStatus={saving ? 'saving' : savedTip ? 'saved' : error ? 'error' : 'idle'}
            onChange={setCode}
            onSave={() => void handleSave()}
          />
        </Suspense>
      </div>
    </div>
  )
}
