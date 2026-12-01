/**
 * The contract types the copied leaf components need from the chat shell.
 * The leaf components themselves live beside this file in `dsh/`.
 */

import type { SnapshotSelectorHook } from '@deepseek-ai/dsh-client-store'

export type TranslateParams = Readonly<Record<string, string | number>>

export type Translate = (key: string, params?: TranslateParams) => string

export interface ChatViewSlotProps {
  readonly t: Translate
}

/** Mirrors ui-chat `ChatPresentationPolicy` in the `standard` work-details mode. */
export interface ChatPresentationPolicy {
  readonly foldCompletedTurns: boolean
  readonly stepGrouping: 'collapsed' | 'history' | 'none'
  readonly liveProcessDetail: boolean
  readonly settledReasoningPreview: boolean
}

export type UsePresentation = SnapshotSelectorHook<ChatPresentationPolicy>

export type UseDisclosure = () => {
  readonly expanded: boolean
  readonly setExpanded: (open: boolean) => void
  readonly toggle: () => void
}
