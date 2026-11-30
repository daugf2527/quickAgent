import { useEffect, useMemo, useRef, useState } from 'react'
import clsx from 'clsx'
import { Compartment, EditorState, RangeSetBuilder, StateEffect, StateField, type Extension } from '@codemirror/state'
import {
  Decoration,
  EditorView,
  GutterMarker,
  crosshairCursor,
  drawSelection,
  dropCursor,
  gutter,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
  type DecorationSet,
} from '@codemirror/view'
import {
  HighlightStyle,
  bracketMatching,
  foldGutter,
  foldKeymap,
  indentOnInput,
  syntaxHighlighting,
} from '@codemirror/language'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { highlightSelectionMatches, openSearchPanel, search, searchKeymap } from '@codemirror/search'
import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete'
import { tags as t } from '@lezer/highlight'
import type { PreviewTheme } from '../filePreview.ts'
import { resolveCodeLanguage } from './codeLanguages.ts'
import css from './CodeFileEditor.module.css'

export interface CodeFileEditorProps {
  readonly value: string
  readonly filename: string
  readonly theme: PreviewTheme
  readonly readOnly: boolean
  readonly highlightLine?: number | undefined
  readonly changedLines?: ReadonlyMap<number, 'add' | 'mod'> | undefined
  readonly dirty?: boolean | undefined
  readonly saveStatus?: 'idle' | 'saving' | 'saved' | 'error' | undefined
  readonly onChange?: ((nextValue: string) => void) | undefined
  readonly onSave?: (() => void) | undefined
}

const lightHighlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword], color: '#cf222e', fontWeight: '500' },
  { tag: [t.definitionKeyword, t.modifier], color: '#8250df', fontWeight: '500' },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: '#6e7781', fontStyle: 'italic' },
  { tag: [t.string, t.special(t.string), t.regexp], color: '#0a6c3c' },
  { tag: [t.number, t.integer, t.float, t.bool, t.null, t.atom], color: '#0550ae' },
  { tag: [t.className, t.typeName, t.namespace, t.macroName], color: '#0b7285' },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.labelName], color: '#6639ba' },
  { tag: [t.definition(t.variableName), t.definition(t.propertyName)], color: '#1f2937' },
  { tag: [t.propertyName, t.attributeName], color: '#953800' },
  { tag: [t.tagName], color: '#116329' },
  { tag: [t.operator, t.punctuation, t.separator, t.bracket], color: '#4b5563' },
  { tag: [t.variableName], color: '#1f2937' },
  { tag: [t.meta, t.annotation, t.processingInstruction], color: '#9a6700' },
  { tag: [t.heading], color: '#0550ae', fontWeight: '700' },
  { tag: [t.link, t.url], color: '#0969da', textDecoration: 'underline' },
  { tag: [t.strong], fontWeight: '700' },
  { tag: [t.emphasis], fontStyle: 'italic' },
  { tag: [t.strikethrough], textDecoration: 'line-through' },
  { tag: [t.invalid], color: '#dc2626', textDecoration: 'underline wavy' },
])

const darkHighlight = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword], color: '#ff7b72', fontWeight: '500' },
  { tag: [t.definitionKeyword, t.modifier], color: '#d2a8ff', fontWeight: '500' },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: '#8b949e', fontStyle: 'italic' },
  { tag: [t.string, t.special(t.string), t.regexp], color: '#7ee787' },
  { tag: [t.number, t.integer, t.float, t.bool, t.null, t.atom], color: '#79c0ff' },
  { tag: [t.className, t.typeName, t.namespace, t.macroName], color: '#56d4dd' },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.labelName], color: '#d2a8ff' },
  { tag: [t.definition(t.variableName), t.definition(t.propertyName)], color: '#e6edf3' },
  { tag: [t.propertyName, t.attributeName], color: '#ffa657' },
  { tag: [t.tagName], color: '#7ee787' },
  { tag: [t.operator, t.punctuation, t.separator, t.bracket], color: '#9ca3af' },
  { tag: [t.variableName], color: '#e6edf3' },
  { tag: [t.meta, t.annotation, t.processingInstruction], color: '#e3b341' },
  { tag: [t.heading], color: '#79c0ff', fontWeight: '700' },
  { tag: [t.link, t.url], color: '#58a6ff', textDecoration: 'underline' },
  { tag: [t.strong], fontWeight: '700' },
  { tag: [t.emphasis], fontStyle: 'italic' },
  { tag: [t.strikethrough], textDecoration: 'line-through' },
  { tag: [t.invalid], color: '#f85149', textDecoration: 'underline wavy' },
])

const lightEditorTheme = EditorView.theme({
  '&': {
    backgroundColor: 'var(--codex-surface-bg, #ffffff)',
    color: '#1f2937',
  },
  '.cm-gutters': {
    backgroundColor: 'var(--codex-panel-bg, #f8fafc)',
    color: '#6b7280',
  },
  '.cm-activeLine': {
    backgroundColor: 'rgba(29, 158, 117, 0.06)',
  },
  '.cm-activeLineGutter': {
    backgroundColor: 'rgba(29, 158, 117, 0.11)',
    color: '#111827',
    fontWeight: '600',
  },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection': {
    backgroundColor: 'rgba(29, 158, 117, 0.22)',
  },
  '.cm-selectionMatch': {
    backgroundColor: 'rgba(29, 158, 117, 0.14)',
    borderRadius: '2px',
  },
  '&.cm-focused .cm-matchingBracket': {
    backgroundColor: 'rgba(29, 158, 117, 0.24)',
    outline: '1px solid rgba(29, 158, 117, 0.5)',
    borderRadius: '2px',
  },
  '.cm-searchMatch': {
    backgroundColor: 'rgba(245, 158, 11, 0.30)',
    borderRadius: '2px',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    backgroundColor: 'rgba(245, 158, 11, 0.58)',
  },
  '.cm-cursor': {
    borderLeftColor: '#1d9e75',
    borderLeftWidth: '2px',
  },
}, { dark: false })

const darkEditorTheme = EditorView.theme({
  '&': {
    backgroundColor: 'var(--codex-surface-bg, #0f141b)',
    color: '#e6edf3',
  },
  '.cm-gutters': {
    backgroundColor: 'var(--codex-panel-bg, #151b23)',
    color: '#8b949e',
  },
  '.cm-activeLine': {
    backgroundColor: 'rgba(52, 211, 153, 0.08)',
  },
  '.cm-activeLineGutter': {
    backgroundColor: 'rgba(52, 211, 153, 0.14)',
    color: '#e6edf3',
    fontWeight: '600',
  },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection': {
    backgroundColor: 'rgba(52, 211, 153, 0.28)',
  },
  '.cm-selectionMatch': {
    backgroundColor: 'rgba(52, 211, 153, 0.18)',
    borderRadius: '2px',
  },
  '&.cm-focused .cm-matchingBracket': {
    backgroundColor: 'rgba(52, 211, 153, 0.28)',
    outline: '1px solid rgba(52, 211, 153, 0.55)',
    borderRadius: '2px',
  },
  '.cm-searchMatch': {
    backgroundColor: 'rgba(251, 191, 36, 0.28)',
    borderRadius: '2px',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    backgroundColor: 'rgba(251, 191, 36, 0.55)',
  },
  '.cm-cursor': {
    borderLeftColor: '#34d399',
    borderLeftWidth: '2px',
  },
}, { dark: true })

// Target line highlight decoration (supports `:line` links & Playwright `[data-line][data-highlighted]`)
const setTargetLineEffect = StateEffect.define<number | undefined>()

const targetLineField = StateField.define<DecorationSet>({
  create() {
    return Decoration.none
  },
  update(decorations, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setTargetLineEffect)) {
        const lineNo = effect.value
        if (!lineNo || lineNo < 1 || lineNo > tr.state.doc.lines) {
          return Decoration.none
        }
        const line = tr.state.doc.line(lineNo)
        const builder = new RangeSetBuilder<Decoration>()
        builder.add(
          line.from,
          line.from,
          Decoration.line({
            class: 'cm-targetLine',
            attributes: {
              'data-line': String(lineNo),
              'data-highlighted': 'true',
            },
          }),
        )
        return builder.finish()
      }
    }
    return decorations.map(tr.changes)
  },
  provide: field => EditorView.decorations.from(field),
})

// Git / session change markers in gutter
class DiffBarMarker extends GutterMarker {
  readonly kind: 'add' | 'mod'
  constructor(kind: 'add' | 'mod') {
    super()
    this.kind = kind
  }
  override eq(other: GutterMarker): boolean {
    return other instanceof DiffBarMarker && other.kind === this.kind
  }
  override toDOM(): HTMLElement {
    const el = document.createElement('span')
    el.className = this.kind === 'add' ? 'cm-diffMarkerAdd' : 'cm-diffMarkerMod'
    el.title = this.kind === 'add' ? '新增行' : '修改行'
    return el
  }
}

const addMarker = new DiffBarMarker('add')
const modMarker = new DiffBarMarker('mod')

const setDiffLinesEffect = StateEffect.define<ReadonlyMap<number, 'add' | 'mod'> | undefined>()

const diffLinesField = StateField.define<ReadonlyMap<number, 'add' | 'mod'> | undefined>({
  create() {
    return undefined
  },
  update(value, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setDiffLinesEffect)) return effect.value
    }
    return value
  },
})

const diffGutterExtension = gutter({
  class: 'cm-diffGutter',
  lineMarker(view, line) {
    const map = view.state.field(diffLinesField, false)
    if (!map || map.size === 0) return null
    const lineNo = view.state.doc.lineAt(line.from).number
    const kind = map.get(lineNo)
    if (kind === 'add') return addMarker
    if (kind === 'mod') return modMarker
    return null
  },
  lineMarkerChange(update) {
    return update.transactions.some(tr => tr.effects.some(e => e.is(setDiffLinesEffect)))
  },
})

function themeExtensions(theme: PreviewTheme): Extension {
  return theme === 'dark'
    ? [darkEditorTheme, syntaxHighlighting(darkHighlight)]
    : [lightEditorTheme, syntaxHighlighting(lightHighlight)]
}

export default function CodeFileEditor({
  value,
  filename,
  theme,
  readOnly,
  highlightLine,
  changedLines,
  dirty,
  saveStatus,
  onChange,
  onSave,
}: CodeFileEditorProps) {
  const mountRef = useRef<HTMLDivElement | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  const themeCompartment = useRef(new Compartment())
  const langCompartment = useRef(new Compartment())
  const readOnlyCompartment = useRef(new Compartment())
  const wrapCompartment = useRef(new Compartment())
  const onChangeRef = useRef(onChange)
  const onSaveRef = useRef(onSave)
  onChangeRef.current = onChange
  onSaveRef.current = onSave

  const [wordWrap, setWordWrap] = useState(false)
  const [cursor, setCursor] = useState<{ line: number; col: number; lines: number }>(() => ({
    line: highlightLine ?? 1,
    col: 1,
    lines: Math.max(1, value.split('\n').length),
  }))

  const langInfo = useMemo(() => resolveCodeLanguage(filename), [filename])

  // Create EditorView once per mount.
  useEffect(() => {
    const parent = mountRef.current
    if (!parent) return

    const saveKeymap = keymap.of([
      {
        key: 'Mod-s',
        preventDefault: true,
        run: () => {
          onSaveRef.current?.()
          return true
        },
      },
    ])

    const updateListener = EditorView.updateListener.of(update => {
      if (update.docChanged) {
        onChangeRef.current?.(update.state.doc.toString())
      }
      if (update.selectionSet || update.docChanged) {
        const head = update.state.selection.main.head
        const line = update.state.doc.lineAt(head)
        setCursor({
          line: line.number,
          col: head - line.from + 1,
          lines: update.state.doc.lines,
        })
      }
    })

    const state = EditorState.create({
      doc: value,
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        diffLinesField,
        diffGutterExtension,
        foldGutter(),
        highlightSpecialChars(),
        history(),
        drawSelection(),
        dropCursor(),
        EditorState.allowMultipleSelections.of(true),
        indentOnInput(),
        bracketMatching(),
        closeBrackets(),
        rectangularSelection(),
        crosshairCursor(),
        highlightActiveLine(),
        highlightSelectionMatches(),
        search({ top: true }),
        targetLineField,
        saveKeymap,
        keymap.of([
          ...closeBracketsKeymap,
          ...defaultKeymap,
          ...searchKeymap,
          ...historyKeymap,
          ...foldKeymap,
          indentWithTab,
        ]),
        themeCompartment.current.of(themeExtensions(theme)),
        langCompartment.current.of([]),
        readOnlyCompartment.current.of([
          EditorState.readOnly.of(readOnly),
          EditorView.editable.of(!readOnly),
        ]),
        wrapCompartment.current.of(wordWrap ? EditorView.lineWrapping : []),
        EditorView.contentAttributes.of({
          'aria-label': readOnly ? '只读代码' : '代码编辑器',
          spellcheck: 'false',
        }),
        updateListener,
      ],
    })

    const view = new EditorView({ state, parent })
    viewRef.current = view

    // Apply initial highlightLine & scroll into view.
    if (highlightLine && highlightLine >= 1 && highlightLine <= view.state.doc.lines) {
      const target = view.state.doc.line(highlightLine)
      view.dispatch({
        effects: [
          setTargetLineEffect.of(highlightLine),
          EditorView.scrollIntoView(target.from, { y: 'center' }),
        ],
      })
    }
    if (changedLines && changedLines.size > 0) {
      view.dispatch({ effects: setDiffLinesEffect.of(changedLines) })
    }

    return () => {
      view.destroy()
      viewRef.current = null
    }
    // Intentionally mount once; dynamic updates go through compartments/dispatch below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Sync external value changes (e.g. file reload, revert, disk update).
  useEffect(() => {
    const view = viewRef.current
    if (!view) return
    const current = view.state.doc.toString()
    if (current === value) return
    const scrollTop = view.scrollDOM.scrollTop
    const scrollLeft = view.scrollDOM.scrollLeft
    view.dispatch({
      changes: { from: 0, to: current.length, insert: value },
    })
    view.scrollDOM.scrollTop = scrollTop
    view.scrollDOM.scrollLeft = scrollLeft
  }, [value])

  // Reconfigure theme smoothly without remounting.
  useEffect(() => {
    viewRef.current?.dispatch({
      effects: themeCompartment.current.reconfigure(themeExtensions(theme)),
    })
  }, [theme])

  // Reconfigure readOnly state smoothly.
  useEffect(() => {
    viewRef.current?.dispatch({
      effects: readOnlyCompartment.current.reconfigure([
        EditorState.readOnly.of(readOnly),
        EditorView.editable.of(!readOnly),
      ]),
    })
  }, [readOnly])

  // Reconfigure wordWrap smoothly.
  useEffect(() => {
    viewRef.current?.dispatch({
      effects: wrapCompartment.current.reconfigure(wordWrap ? EditorView.lineWrapping : []),
    })
  }, [wordWrap])

  // Lazy-load CodeMirror language grammar for this filename.
  useEffect(() => {
    let cancelled = false
    if (!langInfo.load) {
      viewRef.current?.dispatch({ effects: langCompartment.current.reconfigure([]) })
      return
    }
    void langInfo.load().then(
      support => {
        if (!cancelled) {
          viewRef.current?.dispatch({ effects: langCompartment.current.reconfigure(support) })
        }
      },
      () => {
        if (!cancelled) {
          viewRef.current?.dispatch({ effects: langCompartment.current.reconfigure([]) })
        }
      },
    )
    return () => { cancelled = true }
  }, [langInfo])

  // Highlight and scroll to requested `:line`.
  useEffect(() => {
    const view = viewRef.current
    if (!view) return
    if (!highlightLine || highlightLine < 1 || highlightLine > view.state.doc.lines) {
      view.dispatch({ effects: setTargetLineEffect.of(undefined) })
      return
    }
    const target = view.state.doc.line(highlightLine)
    view.dispatch({
      effects: [
        setTargetLineEffect.of(highlightLine),
        EditorView.scrollIntoView(target.from, { y: 'center' }),
      ],
    })
  }, [highlightLine, value])

  // Sync diff gutter markers.
  useEffect(() => {
    viewRef.current?.dispatch({ effects: setDiffLinesEffect.of(changedLines) })
  }, [changedLines])

  return (
    <div className={css.container}>
      <div ref={mountRef} className={css.editorMount} />
      <div className={css.statusBar}>
        <div className={css.statusLeft}>
          <span className={css.statusItem}>行 {cursor.line}, 列 {cursor.col}</span>
          <span className={css.statusItem}>共 {cursor.lines} 行</span>
          {readOnly ? (
            <span className={clsx(css.statusBadge, css.badgeReadonly)}>只读</span>
          ) : saveStatus === 'saving' ? (
            <span className={clsx(css.statusBadge, css.badgeDirty)}>保存中…</span>
          ) : dirty ? (
            <span className={clsx(css.statusBadge, css.badgeDirty)}>● 未保存 · Ctrl+S</span>
          ) : saveStatus === 'saved' ? (
            <span className={clsx(css.statusBadge, css.badgeSaved)}>✓ 已保存</span>
          ) : null}
        </div>
        <div className={css.statusRight}>
          <button
            type="button"
            className={css.statusBtn}
            title="在文件中查找/替换 (Ctrl+F)"
            onClick={() => {
              const view = viewRef.current
              if (view) {
                view.focus()
                openSearchPanel(view)
              }
            }}
          >
            查找
          </button>
          <button
            type="button"
            className={clsx(css.statusBtn, wordWrap && css.statusBtnActive)}
            title="切换自动换行"
            onClick={() => setWordWrap(v => !v)}
          >
            {wordWrap ? '已换行' : '不换行'}
          </button>
          <span className={css.statusItem}>{langInfo.label}</span>
        </div>
      </div>
    </div>
  )
}
