export interface Command<C> { run(ctx: C): void; enabled?(ctx: C): boolean }
export class CommandRegistry<C> {
  #commands = new Map<string, Command<C>>()
  register(id: string, command: Command<C>) {
    if (this.#commands.has(id)) throw new Error('Duplicate command: ' + id)
    this.#commands.set(id, command)
    return () => this.#commands.delete(id)
  }
  execute(id: string, ctx: C) {
    const cmd = this.#commands.get(id)
    if (!cmd || cmd.enabled?.(ctx) === false) return false
    cmd.run(ctx); return true
  }
}
type KeyEvent = Pick<KeyboardEvent, 'key'|'ctrlKey'|'metaKey'|'altKey'|'shiftKey'|'isComposing'|'preventDefault'>
export class Keymap<C> {
  #bindings = new Map<string, string>()
  bind(chord: string, id: string) { this.#bindings.set(chord.toLowerCase(), id); return this }
  handle(e: KeyEvent, commands: CommandRegistry<C>, context: C) {
    if (e.isComposing) return false
    const chord = [e.ctrlKey || e.metaKey ? 'mod' : '', e.altKey ? 'alt' : '', e.shiftKey ? 'shift' : '', e.key.toLowerCase()].filter(Boolean).join('+')
    const id = this.#bindings.get(chord)
    if (!id || !commands.execute(id, context)) return false
    e.preventDefault(); return true
  }
}
