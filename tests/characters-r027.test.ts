import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, extname, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { afterEach, describe, expect, test } from 'vitest'
import { CHARACTERS_BACKUP, CHARACTERS_V1, CHARACTERS_V2, CharacterLibrary, wavSeconds, type CharacterOutfitRecord } from '../packages/core/characters.ts'
import { applyPrefs, hasCharacterPrefs, pickPrefs, seedPrefs, wakeWordsFor } from '../packages/core/character-prefs.ts'
import { builtinPrefKeys, characterPrefKeys, tulingSettingsSchema } from '../packages/contracts/tuling.ts'
import { tulingStageOutfit } from '../packages/core/character-catalog.ts'
import type { Asset } from '../packages/contracts/index.ts'

// R027 phase one: characters v2, each character's own settings, default outfits and chat looks by outfit.
const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
function temp() { const d = mkdtempSync(join(tmpdir(), 'characters-r027-')); dirs.push(d); return d }

function fakeAssets(root: string) {
  const assets = new Map<string, Asset & { path: string }>()
  const kindOf = (ext: string): Asset['kind'] => ['.png', '.jpg'].includes(ext) ? 'image' : ext === '.wav' ? 'audio' : 'video'
  const add = (name: string) => {
    const id = randomUUID(), path = join(root, 'library', id + extname(name))
    mkdirSync(join(root, 'library'), { recursive: true }); writeFileSync(path, name)
    assets.set(id, { id, name: basename(name, extname(name)), kind: kindOf(extname(name)), createdAt: '', bytes: 1, width: 1, height: 1, durationMs: kindOf(extname(name)) === 'audio' ? 5000 : 3000, url: `too-asset://media/${id}`, thumbnail: '', source: 'import', path })
    return id
  }
  return { add, port: { get: (id: string) => assets.get(id), path: (id: string) => assets.get(id)!.path, importFile: async (path: string) => assets.get(add(basename(path)))!, remove: async (id: string) => { assets.delete(id) } } }
}
type Outfit = CharacterOutfitRecord & { owner: string }
function open(root: string, assets: ReturnType<typeof fakeAssets>, outfits: Outfit[] = [], selected = { id: 'shirt-v1' }, events: string[] = []) {
  return new CharacterLibrary({
    root: join(root, 'characters'), assets: assets.port,
    outfits: {
      list: id => outfits.filter(o => o.owner === id),
      add: (owner, name, assetId, dailies) => { outfits.push({ owner, id: 'custom-' + randomUUID(), name, assetId, dailies }) },
      removeAll: owner => { for (let i = outfits.length - 1; i >= 0; i--) if (outfits[i].owner === owner) outfits.splice(i, 1) },
    },
    builtin: () => ({ outfits: 13, videos: 9, outfitIds: ['shirt-v1', 'academy-v1'] }),
    selectedOutfit: id => { const mine = id === 'tuling' ? ['shirt-v1', 'academy-v1'] : outfits.filter(o => o.owner === id).map(o => o.id); return mine.includes(selected.id) ? selected.id : mine[0] },
    backup: { files: [join(root, 'tuling', 'settings.json')], states: { desktop: () => ({ selectedOutfitId: selected.id, outfits: outfits.length }) } },
    dialogs: { save: async () => undefined, open: async () => [] },
    draft: async () => ({ persona: 'p', greeting: 'g', examples: [] }),
    generation: async () => 'project',
    changed: () => events.push('changed'), activated: () => events.push('activated'), removed: id => events.push('removed:' + id),
  })
}
const v1Character = (id: string, extra: Record<string, unknown> = {}) => ({
  id, name: '小雪', createdAt: '2026-11-20T00:00:00.000Z', source: { description: '银发猫耳少女' },
  card: { persona: '你是小雪。', greeting: '你来啦', examples: [{ user: '早', reply: '早呀' }] },
  clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: true, ...extra,
})
function writeV1(root: string, data: unknown) {
  mkdirSync(join(root, 'characters'), { recursive: true }); mkdirSync(join(root, 'tuling'), { recursive: true })
  writeFileSync(join(root, 'tuling', 'settings.json'), JSON.stringify({ version: 1, mode: 'local', modelId: 'local', useWake: true, wakeWords: ['小雪', '你好小雪'], speak: true }))
  const text = JSON.stringify(data, null, 2)
  writeFileSync(join(root, 'characters', CHARACTERS_V1), text)
  return text
}

describe('characters v2 migration', () => {
  test('v1 data moves over unchanged, v1 is kept as it was and everything is backed up once', () => {
    const root = temp(), assets = fakeAssets(root)
    const idle = assets.add('idle.mp4'), happy = assets.add('happy.mp4'), voice = assets.add('voice.wav'), picture = assets.add('xue.png')
    const id = `char-${randomUUID()}`
    const old = v1Character(id, { portraitAssetId: picture, clips: { idle: [idle], actions: [] }, expressions: [{ mood: 'happy', clipAssetId: happy }], voice: { referenceAssetId: voice } })
    const v1Text = writeV1(root, { version: 1, active: id, characters: [old] })
    const lib = open(root, assets)
    const state = lib.snapshot()
    expect(state.active).toBe(id)
    expect(state.characters[0]).toMatchObject(old)   // every v1 field is there as it was
    expect(state.characters[0].status).toBeUndefined()   // absent = ready
    expect(readFileSync(join(root, 'characters', CHARACTERS_V1), 'utf8')).toBe(v1Text)
    const v2 = JSON.parse(readFileSync(join(root, 'characters', CHARACTERS_V2), 'utf8'))
    expect(v2).toMatchObject({ version: 2, active: id, migratedFrom: { version: 1 } })
    const backup = join(root, 'characters', CHARACTERS_BACKUP)
    expect(readdirSync(backup).sort()).toEqual(['0-characters.json', '1-settings.json', 'README.txt', 'desktop.json'])
    expect(readFileSync(join(backup, '0-characters.json'), 'utf8')).toBe(v1Text)
    expect(JSON.parse(readFileSync(join(backup, 'desktop.json'), 'utf8'))).toEqual({ selectedOutfitId: 'shirt-v1', outfits: 0 })
    // Her chat look is the same as before: her own idle clips (no outfit has a look of its own yet).
    expect(lib.chatIdle(id)).toEqual([idle])
  })

  test('running again changes nothing: no second migration, the backup is never overwritten', () => {
    const root = temp(), assets = fakeAssets(root), id = `char-${randomUUID()}`
    writeV1(root, { version: 1, active: id, characters: [v1Character(id)] })
    const first = open(root, assets)
    first.setPrefs(id, { permission: 'full' })
    const v2 = readFileSync(join(root, 'characters', CHARACTERS_V2), 'utf8')
    const backup = readFileSync(join(root, 'characters', CHARACTERS_BACKUP, '0-characters.json'), 'utf8')
    // An older TooDesktop wrote to v1 meanwhile: v2 is not migrated again from it.
    writeV1(root, { version: 1, active: 'tuling', characters: [] })
    const again = open(root, assets)
    expect(readFileSync(join(root, 'characters', CHARACTERS_V2), 'utf8')).toBe(v2)
    expect(readFileSync(join(root, 'characters', CHARACTERS_BACKUP, '0-characters.json'), 'utf8')).toBe(backup)
    expect(again.snapshot().active).toBe(id)
    expect(again.prefs(id)).toEqual({ permission: 'full' })
  })

  test('an unreadable v2 is kept aside and v1 is moved over again; an unreadable v1 is copied, never changed', () => {
    const root = temp(), assets = fakeAssets(root), id = `char-${randomUUID()}`
    writeV1(root, { version: 1, active: id, characters: [v1Character(id)] })
    open(root, assets)
    writeFileSync(join(root, 'characters', CHARACTERS_V2), '{broken')
    expect(open(root, assets).snapshot().characters.map(c => c.id)).toEqual([id])
    expect(readdirSync(join(root, 'characters')).some(f => f.startsWith(CHARACTERS_V2 + '.unreadable-'))).toBe(true)

    const other = temp()
    mkdirSync(join(other, 'characters'), { recursive: true }); writeFileSync(join(other, 'characters', CHARACTERS_V1), 'not json')
    const lib = open(other, fakeAssets(other))
    expect(lib.snapshot().characters).toEqual([])
    expect(readFileSync(join(other, 'characters', CHARACTERS_V1), 'utf8')).toBe('not json')
    expect(readdirSync(join(other, 'characters')).some(f => f.startsWith(CHARACTERS_V1 + '.unreadable-'))).toBe(true)
  })

  test('no data at all: a clean v2 with 图零零 active', () => {
    const root = temp(), lib = open(root, fakeAssets(root))
    expect(lib.snapshot()).toMatchObject({ active: 'tuling', characters: [], defaultOutfits: {}, outfitLooks: {} })
    expect(existsSync(join(root, 'characters', CHARACTERS_V2))).toBe(true)
  })
})

describe('default outfits', () => {
  test('a character from before with a picture and no outfits gets one, once; her first outfit is the default otherwise', () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = []
    const picture = assets.add('xue.png'), dress = assets.add('dress.png')
    const a = `char-${randomUUID()}`, b = `char-${randomUUID()}`, c = `char-${randomUUID()}`
    outfits.push({ owner: b, id: 'custom-' + randomUUID(), name: '校服', assetId: dress, dailies: [] })
    writeV1(root, { version: 1, active: 'tuling', characters: [v1Character(a, { portraitAssetId: picture }), v1Character(b), v1Character(c)] })
    const lib = open(root, assets, outfits)
    expect(lib.ensureDefaultOutfits()).toBe(1)
    const made = outfits.find(o => o.owner === a)!
    expect(made).toMatchObject({ name: '默认服装', assetId: picture, dailies: [] })
    expect(lib.snapshot().defaultOutfits).toEqual({ [a]: made.id, [b]: outfits.find(o => o.owner === b)!.id })
    expect(lib.ensureDefaultOutfits()).toBe(0)
    // The user deletes it: it is not made again (also after a restart).
    outfits.splice(outfits.indexOf(made), 1)
    expect(open(root, assets, outfits).ensureDefaultOutfits()).toBe(0)
    expect(outfits.filter(o => o.owner === a)).toEqual([])
  })

  test('characters created or imported after the change are not given one behind the user’s back', async () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = []
    const lib = open(root, assets, outfits), picture = assets.add('new.png')
    await lib.command({ type: 'character.save', character: { name: '阿狸', source: { description: '' }, card: { persona: '', greeting: '', examples: [] }, portraitAssetId: picture, clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: true } })
    expect(lib.ensureDefaultOutfits()).toBe(0)
    expect(outfits).toEqual([])
  })
})

describe('chat looks follow the outfit', () => {
  test('the worn outfit’s idle videos win; other outfits and removed videos fall back to her own clips', async () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = [], selected = { id: 'shirt-v1' }
    const id = `char-${randomUUID()}`, own = assets.add('own.mp4'), look = assets.add('look.mp4'), picture = assets.add('p.png')
    outfits.push({ owner: id, id: 'custom-' + randomUUID(), name: '默认服装', assetId: picture, dailies: [] }, { owner: id, id: 'custom-' + randomUUID(), name: '校服', assetId: picture, dailies: [] })
    writeV1(root, { version: 1, active: id, characters: [v1Character(id, { clips: { idle: [own], actions: [] } })] })
    const events: string[] = [], lib = open(root, assets, outfits, selected, events)
    const [first, second] = outfits
    await lib.command({ type: 'character.outfit.look', id, outfitId: second.id, look: { idle: [look] } })
    expect(events).toContain('activated')   // she is active: the chat stage reloads
    expect(lib.chatIdle(id)).toEqual([own])      // wearing her first outfit (the selected one is 图零零's)
    selected.id = second.id
    expect(lib.chatIdle(id)).toEqual([look])
    selected.id = first.id
    expect(lib.chatIdle(id)).toEqual([own])
    expect(lib.usedBy(look)).toEqual(['小雪'])
    await lib.command({ type: 'character.outfit.look', id, outfitId: second.id, look: { idle: [] } })
    expect(lib.snapshot().outfitLooks).toEqual({})
  })

  test('only her own outfits (or 图零零’s built-in ones) and only videos', async () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = []
    const id = `char-${randomUUID()}`, video = assets.add('v.mp4'), picture = assets.add('p.png')
    outfits.push({ owner: 'someone', id: 'custom-' + randomUUID(), name: 'x', assetId: picture, dailies: [] })
    writeV1(root, { version: 1, active: 'tuling', characters: [v1Character(id)] })
    const lib = open(root, assets, outfits)
    await expect(lib.command({ type: 'character.outfit.look', id, outfitId: outfits[0].id, look: { idle: [video] } })).rejects.toThrow('不属于')
    await expect(lib.command({ type: 'character.outfit.look', id: 'tuling', outfitId: 'academy-v1', look: { idle: [picture] } })).rejects.toThrow('不是视频')
    await lib.command({ type: 'character.outfit.look', id: 'tuling', outfitId: 'academy-v1', look: { idle: [video] } })
    expect(lib.chatIdle('tuling')).toEqual([])           // wearing the shirt: her bundled videos play
    expect(lib.usedBy(video)).toEqual(['图零零'])
  })

  test('deleting a character forgets her settings, default outfit and outfit looks', async () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = []
    const id = `char-${randomUUID()}`, video = assets.add('v.mp4'), picture = assets.add('p.png')
    writeV1(root, { version: 1, active: id, characters: [v1Character(id, { portraitAssetId: picture })] })
    const lib = open(root, assets, outfits)
    lib.ensureDefaultOutfits(); lib.setPrefs(id, { greetings: false })
    await lib.command({ type: 'character.outfit.look', id, outfitId: outfits[0].id, look: { idle: [video] } })
    await lib.command({ type: 'character.remove', id })
    expect(lib.prefs(id)).toBeUndefined()
    expect(lib.snapshot()).toMatchObject({ active: 'tuling', defaultOutfits: {}, outfitLooks: {} })
    lib.setPrefs(id, { greetings: true })                // a late write for a deleted character is dropped
    expect(lib.prefs(id)).toBeUndefined()
  })
})

describe('each character’s own settings', () => {
  const settings = tulingSettingsSchema.parse({ version: 1, mode: 'online', modelId: 'online', useWake: true, wakeWords: ['小雪', '你好小雪'], speak: true, permission: 'full', persona: 'gentle', userName: '阿康', greetings: false })

  test('the first record is the settings as they are, so nothing changes after the upgrade', () => {
    const seeded = seedPrefs(settings, '小雪', true)
    expect(hasCharacterPrefs(seeded)).toBe(true)
    expect(applyPrefs(settings, pickPrefs(settings, builtinPrefKeys), seeded)).toEqual(settings)
    expect(Object.keys(seeded).sort()).toEqual([...characterPrefKeys].sort())
  })

  test('switching to a character the first time gives her own wake words; 图零零 gets hers', () => {
    expect(seedPrefs(settings, '阿狸', false).wakeWords).toEqual(['阿狸', '你好阿狸'])
    expect(seedPrefs(settings, undefined, false).wakeWords).toEqual(['图零零', '你好图零零'])
    expect(wakeWordsFor('Alice', ['小雪'])).toEqual(['小雪'])          // not a Chinese name: keep the current ones
    expect(wakeWordsFor('一二三四五六七', [])).toEqual(['一二三四五六七']) // 7 characters: no 你好 prefix (too long)
  })

  test('her keys come from her record, 图零零’s persona and taught actions from 图零零’s, the rest is shared', () => {
    const own = { ...seedPrefs(settings, '阿狸', false), permission: 'chat' as const, persona: 'tease' as const }
    const builtin = { persona: 'buddy' as const, customPersona: '', customActions: [] }
    const effective = applyPrefs(settings, builtin, own)
    expect(effective).toMatchObject({ mode: 'online', wakeWords: ['阿狸', '你好阿狸'], permission: 'chat', persona: 'buddy', userName: '阿康' })
  })
})

describe('phase two: her settings from the character page', () => {
  test('character.prefs saves a character who is not active and merges with what she had; the active one goes through the chat', async () => {
    const root = temp(), assets = fakeAssets(root), a = `char-${randomUUID()}`, b = `char-${randomUUID()}`
    writeV1(root, { version: 1, active: a, characters: [v1Character(a), v1Character(b, { name: '阿狸' })] })
    const lib = open(root, assets)
    await lib.command({ type: 'character.prefs', id: b, prefs: { greetings: false } })
    await lib.command({ type: 'character.prefs', id: b, prefs: { wakeWords: ['小狐狸'], wakeCustom: true } })
    expect(lib.prefs(b)).toEqual({ greetings: false, wakeWords: ['小狐狸'], wakeCustom: true })
    expect(lib.snapshot().prefs[b]).toEqual({ greetings: false, wakeWords: ['小狐狸'], wakeCustom: true })
    await expect(lib.command({ type: 'character.prefs', id: a, prefs: { greetings: false } })).rejects.toThrow('聊天设置')
    await expect(lib.command({ type: 'character.prefs', id: `char-${randomUUID()}`, prefs: {} })).rejects.toThrow('删除')
  })

  test('values saved before she was ever active win over her starting ones; chosen wake words stop following her name', () => {
    const settings = tulingSettingsSchema.parse({ version: 1, mode: 'online', modelId: 'online', useWake: true, wakeWords: ['小雪', '你好小雪'], speak: true, greetings: true })
    const saved = { greetings: false, wakeWords: ['小狐狸'], wakeCustom: true }
    const own = { ...seedPrefs(settings, '阿狸', false), ...pickPrefs(saved, characterPrefKeys) }
    expect(own).toMatchObject({ greetings: false, wakeWords: ['小狐狸'], wakeCustom: true, speak: true })
    expect(seedPrefs(settings, '阿狸', false)).toMatchObject({ wakeWords: ['阿狸', '你好阿狸'], wakeCustom: false })
    expect(hasCharacterPrefs({ ...seedPrefs(settings, '阿狸', false), wakeCustom: undefined })).toBe(true)
  })

  test('猜拳 and 打碟 always use 图零零: her own outfits keep theirs, the user’s outfits use her default skin', () => {
    expect(tulingStageOutfit('academy-v1')?.id).toBe('academy-v1')
    expect(tulingStageOutfit('custom-' + randomUUID())?.id).toBe('original-4k-v1')
    expect(tulingStageOutfit('not-an-outfit')).toBeUndefined()
    expect(tulingStageOutfit(null)).toBeUndefined()
  })
})

describe('her voice from any recording (R027)', () => {
  const wav = (seconds: number, rate = 24000) => {
    const samples = Math.round(seconds * rate), b = Buffer.alloc(44 + samples * 2)
    b.write('RIFF', 0); b.writeUInt32LE(36 + samples * 2, 4); b.write('WAVE', 8); b.write('fmt ', 12); b.writeUInt32LE(16, 16)
    b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22); b.writeUInt32LE(rate, 24); b.writeUInt32LE(rate * 2, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34)
    b.write('data', 36); b.writeUInt32LE(samples * 2, 40)
    return b
  }
  test('a PCM WAV is measured; anything else is not', () => {
    expect(wavSeconds(wav(7.5))).toBeCloseTo(7.5, 3)
    expect(wavSeconds(Buffer.from('not a wav at all, definitely not a wav file here'))).toBeUndefined()
  })
  test('character.voice.save keeps 5–30 s recordings as her voice and refuses the rest', async () => {
    const root = temp(), assets = fakeAssets(root), id = `char-${randomUUID()}`
    writeV1(root, { version: 1, active: 'tuling', characters: [v1Character(id)] })
    const lib = open(root, assets)
    const r = await lib.command({ type: 'character.voice.save', id, wav: wav(8).toString('base64'), name: '小雪的录音.mp3', consent: true }) as { assetId: string; seconds: number }
    expect(r.seconds).toBeCloseTo(8, 2)
    expect(lib.get(id)!.voice.referenceAssetId).toBe(r.assetId)
    await expect(lib.command({ type: 'character.voice.save', id, wav: wav(3).toString('base64'), name: 'short', consent: true })).rejects.toThrow('太短')
    await expect(lib.command({ type: 'character.voice.save', id, wav: wav(40).toString('base64'), name: 'long', consent: true })).rejects.toThrow('太长')
    await expect(lib.command({ type: 'character.voice.save', id: 'tuling', wav: wav(8).toString('base64'), name: 'x', consent: true })).rejects.toThrow('内置')
    expect(existsSync(join(root, 'characters')) && readdirSync(join(root, 'characters')).some(f => f.startsWith('voice-'))).toBe(false)   // the temporary folder is gone
  })
})

describe('character packages v2 (R027)', () => {
  test('export → import carries outfit chat looks and her own settings, never permissions, the user card or memory', async () => {
    const root = temp(), assets = fakeAssets(root), outfits: Outfit[] = [], pack = join(root, '小雪.toochar')
    const id = `char-${randomUUID()}`, picture = assets.add('p.png'), look = assets.add('待机.mp4'), daily = assets.add('日常.mp4')
    writeV1(root, { version: 1, active: 'tuling', characters: [v1Character(id, { portraitAssetId: picture })] })
    const lib = new CharacterLibrary({
      root: join(root, 'characters'), assets: { ...assets.port, importFile: async (path: string) => assets.port.get(assets.add(basename(path)))! },
      outfits: { list: o => outfits.filter(x => x.owner === o), add: (owner, name, assetId, dailies) => { outfits.push({ owner, id: 'custom-' + randomUUID(), name, assetId, dailies }) }, removeAll: () => {} },
      builtin: () => ({ outfits: 13, videos: 9, outfitIds: [] }), selectedOutfit: () => undefined,
      dialogs: { save: async () => pack, open: async () => [pack] }, draft: async () => ({ persona: '', greeting: '', examples: [] }), generation: async () => 'p',
      changed: () => {}, activated: () => {}, removed: () => {},
    })
    lib.ensureDefaultOutfits()
    outfits[0].dailies = [daily]
    await lib.command({ type: 'character.outfit.look', id, outfitId: outfits[0].id, look: { idle: [look] } })
    lib.setPrefs(id, { greetings: false, wakeWords: ['小狐狸'], wakeCustom: true, permission: 'full', userName: '阿康', userProfile: '程序员', speak: false, useWake: true })
    const result = await lib.command({ type: 'character.export', id }) as { files: number }
    expect(result.files).toBe(3)
    const { added } = await lib.command({ type: 'character.import' }) as { added: string[] }
    const copy = lib.snapshot().characters.find(c => c.name === added[0])!
    const theirs = outfits.filter(o => o.owner === copy.id)
    expect(theirs).toHaveLength(1)
    const idle = lib.snapshot().outfitLooks[theirs[0].id].idle
    expect(idle).toHaveLength(1); expect(idle[0]).not.toBe(look)
    expect(lib.snapshot().defaultOutfits[copy.id]).toBe(theirs[0].id)
    expect(lib.prefs(copy.id)).toEqual({ greetings: false, wakeWords: ['小狐狸'], wakeCustom: true, speak: false, useWake: true })   // no permission, no user card
  })
})
