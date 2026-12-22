import { useEffect, useRef, useState, type ChangeEvent, type ClipboardEvent, type MouseEvent, type RefObject } from 'react'
import {
  alternatePasteText, clipboardHasFileUriList, extractClipboardFiles,
  isPasteShortcut, readFallbackClipboardFiles, type KeyEventLike,
} from './clipboardPaste.ts'

const missing = '未能读取粘贴内容，请重新复制，或用附件按钮选择文件。'

export function useComposerPaste(key: string, disabled: boolean, add: (files: File[]) => void, input: RefObject<HTMLTextAreaElement>) {
  const [notice, setNotice] = useState('')
  const timer = useRef<number>()
  const generation = useRef(0)
  // Only a desktop WebView with a local backend shares the host clipboard.
  const local = '__TAURI_INTERNALS__' in window &&
    ['localhost', '127.0.0.1', '[::1]', 'tauri.localhost'].includes(location.hostname)
  function cancel() {
    generation.current++
    window.clearTimeout(timer.current)
  }
  useEffect(() => {
    setNotice('')
    return cancel
  }, [key, disabled])

  function fallback() {
    const current = generation.current
    void readFallbackClipboardFiles().then(files => {
      if (current !== generation.current) return
      if (files.length) add(files)
      else setNotice(missing)
    })
  }

  function onShortcut(event: KeyEventLike) {
    if (!local || disabled || !isPasteShortcut(event)) return
    cancel()
    setNotice('')
    timer.current = window.setTimeout(fallback, 80)
  }

  function onPaste(event: ClipboardEvent<HTMLTextAreaElement>) {
    cancel()
    if (disabled) return
    setNotice('')
    const data = event.clipboardData
    const files = extractClipboardFiles(data)
    const plain = data?.getData('text/plain')
    const fileList = clipboardHasFileUriList(data)
    if (files.length) {
      add(files)
      if (!plain || fileList) event.preventDefault()
      return
    }
    // A normal paste preserves browser undo, selection and the native input event.
    if (plain && !fileList) return
    if (!fileList && data) {
      const text = alternatePasteText(data)
      if (text) {
        event.preventDefault()
        const field = event.currentTarget
        field.setRangeText(text, field.selectionStart, field.selectionEnd, 'end')
        field.dispatchEvent(new Event('input', { bubbles: true }))
        return
      }
    }
    if (local) {
      event.preventDefault()
      fallback()
    } else {
      setNotice(fileList ? '只收到了文件路径，请用附件按钮选择文件。' : missing)
    }
  }
  function focusInput() {
    if (!disabled) input.current?.focus({ preventScroll: true })
  }

  function onPick(event: ChangeEvent<HTMLInputElement>) {
    const picker = event.currentTarget
    if (picker.files?.length) add(Array.from(picker.files))
    picker.value = ''
    focusInput()
  }

  // The attachment rail and padding belong to this input. Let controls and
  // text selections keep their normal behavior, including the caret on click.
  function onCardClick(event: MouseEvent<HTMLElement>) {
    if (event.defaultPrevented || !(event.target instanceof Element)) return
    if (event.target.closest('textarea, input, button, a, label, select, [role="button"], [contenteditable], [tabindex]')) return
    if (window.getSelection()?.isCollapsed === false) return
    focusInput()
  }

  return { onPaste, onShortcut, notice, onPick, onCardClick, focusInput }
}
