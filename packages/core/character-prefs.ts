import { builtinPrefKeys, characterPrefKeys, type TulingCharacterPrefs, type TulingSettings } from '../contracts/tuling.ts'

/**
 * Each character's own settings (R027, docs: 总仓库 docs/方案/R027-TooDesktop按角色改版.md 2.3).
 * TulingChat keeps one effective TulingSettings (what the settings pages show and every reader uses): the shared
 * settings, 图零零's own keys from her record, and the active character's keys from hers.
 */
export const BUILTIN_PREFS_ID = 'tuling'
export const builtinWakeWords = ['图零零', '你好图零零']

type Key = (typeof characterPrefKeys)[number] | (typeof builtinPrefKeys)[number]
export function pickPrefs(s: TulingSettings | TulingCharacterPrefs, keys: readonly Key[]): TulingCharacterPrefs {
  const out: Record<string, unknown> = {}
  for (const k of keys) if (s[k] !== undefined) out[k] = structuredClone(s[k])
  return out as TulingCharacterPrefs
}
/** A record that already has every per-character key (not only 图零零's own keys). */
export function hasCharacterPrefs(p?: TulingCharacterPrefs) { return !!p && characterPrefKeys.every(k => k === 'wakeCustom' || p[k] !== undefined) }

/** The wake words a character starts with: her name when it is 2–8 Chinese characters, 图零零's for her. */
export function wakeWordsFor(name: string | undefined, fallback: string[]): string[] {
  if (name === undefined) return [...builtinWakeWords]
  if (!/^\p{Script=Han}{2,8}$/u.test(name)) return [...fallback]
  return [name, ...(/^\p{Script=Han}{2,6}$/u.test(name) ? ['你好' + name] : [])]
}

/**
 * The first record for a character: the settings as they are now (so nothing changes for her when the data moves
 * over), with her own wake words unless the current ones are already hers (first start after the upgrade).
 */
export function seedPrefs(s: TulingSettings, name: string | undefined, keepWake: boolean): TulingCharacterPrefs {
  const p = pickPrefs(s, characterPrefKeys)
  if (!keepWake) { p.wakeWords = wakeWordsFor(name, s.wakeWords); p.wakeCustom = false }
  return p
}

/** The effective settings: shared ones + 图零零's own keys + the active character's keys. */
export function applyPrefs(s: TulingSettings, builtin: TulingCharacterPrefs | undefined, own: TulingCharacterPrefs | undefined): TulingSettings {
  return { ...s, ...pickPrefs(builtin ?? {}, builtinPrefKeys), ...pickPrefs(own ?? {}, characterPrefKeys) }
}
