import { expect, it, vi } from 'vitest'
import { CommandRegistry, DecorationStore, Keymap } from '../src'
it('dispatches equivalent modifier keys, but not during composition or when disabled', () => {
  const r = new CommandRegistry<boolean>(), run = vi.fn(), preventDefault = vi.fn()
  r.register('replay', { run, enabled: c => c }); const keys = new Keymap<boolean>().bind('mod+shift+z', 'replay')
  const e = { key: 'Z', ctrlKey: false, metaKey: true, altKey: false, shiftKey: true, isComposing: false, preventDefault }
  expect(keys.handle(e, r, false)).toBe(false); expect(keys.handle({ ...e, isComposing: true }, r, true)).toBe(false)
  expect(keys.handle(e, r, true)).toBe(true); expect(run).toHaveBeenCalledOnce(); expect(preventDefault).toHaveBeenCalledOnce()
})
it('adds, updates and removes scoped decorations', () => {
  const d = new DecorationStore(), notify = vi.fn(); d.subscribe(notify)
  d.set({ key:'1', kind:'ai', id:'block', start:0, end:4 }); d.set({ key:'1', kind:'ai', id:'block', start:0, end:6 })
  d.replace('search', [{ key:'2', kind:'search', id:'other', start:1, end:2 }]); expect(d.list('block')[0].end).toBe(6)
  d.delete('1'); expect(d.list().map(x => x.key)).toEqual(['2']); expect(notify).toHaveBeenCalledTimes(4)
})
