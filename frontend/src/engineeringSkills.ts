import type { EngineeringSkill } from './api.ts'

export function toggleId(ids: readonly string[], id: string) {
  return ids.includes(id) ? ids.filter(x => x !== id) : [...ids, id]
}

export function groupSkills(catalog: readonly EngineeringSkill[], query: string, favorites: readonly string[], disabled: readonly string[], manage: boolean) {
  const groups = new Map<string, EngineeringSkill[]>()
  const needle = query.trim().toLowerCase()
  for (const skill of catalog) {
    if (!manage && disabled.includes(skill.id)) continue
    if (![skill.group, skill.title, skill.description, skill.mode, skill.triggers, skill.id].some(v => v.toLowerCase().includes(needle))) continue
    const key = favorites.includes(skill.id) ? '常用' : skill.group
    const items = groups.get(key) ?? []
    items.push(skill)
    groups.set(key, items)
  }
  return [...groups].sort(([a], [b]) => a === '常用' ? -1 : b === '常用' ? 1 : 0)
}

export function readIds(key: string): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem('engineering.' + key) ?? '[]')
    if (Array.isArray(value)) return value.filter((x): x is string => typeof x === 'string')
  } catch { /* Private browsing can disable local storage. */ }
  return []
}

export function saveIds(key: string, ids: string[]) {
  try { localStorage.setItem('engineering.' + key, JSON.stringify(ids)) } catch { /* Session only. */ }
}
