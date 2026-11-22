import { copyFileSync, createWriteStream, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { basename, extname, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { pipeline } from 'node:stream/promises'
import type { Readable } from 'node:stream'
import yauzl from 'yauzl'
import yazl from 'yazl'
import { z } from 'zod'
import {
  characterMoods,
  BUILTIN_CHARACTER, CHARACTER_CANDIDATES, characterChatLookSchema, characterImageKinds, characterSchema, type Character, type CharacterCommand, type CharacterDraftCard, type CharacterExportResult,
  type CharacterGenerationResult, type CharacterImageKind, type CharacterImageResult, type CharacterImportResult, type CharacterMood, type CharactersState, type CharacterSummary,
  type CharacterVoiceResult,
} from '../contracts/characters.ts'
import { imageRequest } from './generation-templates.ts'
import type { Asset } from '../contracts/index.ts'
import { tulingCharacterPrefsSchema, type TulingCharacterPrefs } from '../contracts/tuling.ts'
import { AppError } from './store.ts'

const MAX_CHARACTERS = 100
const v1Schema = z.object({ version: z.literal(1), active: z.string(), characters: z.array(characterSchema).max(MAX_CHARACTERS) }).strict()
/**
 * R027 (characters by role): v2 adds each character's own settings, her default outfit and the chat looks of
 * outfits. It lives in characters.v2.json; characters.json (v1) is left as it was, so an older TooDesktop still
 * opens the characters it knew.
 */
const fileSchema = z.object({
  version: z.literal(2), active: z.string(), characters: z.array(characterSchema).max(MAX_CHARACTERS),
  /** Her own settings by character id ('tuling' = 图零零), see packages/core/character-prefs.ts. */
  prefs: z.record(z.string(), tulingCharacterPrefsSchema).default({}),
  /** Her default outfit by character id. */
  defaultOutfits: z.record(z.string(), z.string().max(80)).default({}),
  /** Characters whose default outfit was settled (made once, never again if the user deletes it). */
  defaultOutfitsDone: z.array(z.string()).max(MAX_CHARACTERS * 2).default([]),
  /** Chat looks by outfit id. */
  outfitLooks: z.record(z.string(), characterChatLookSchema).default({}),
  /** R027 创建角色: generated pictures not chosen yet, by character id (newest last, at most CHARACTER_CANDIDATES per kind). */
  candidates: z.record(z.string(), z.object({ turnaround: z.array(z.string().uuid()).max(CHARACTER_CANDIDATES).optional(), cover: z.array(z.string().uuid()).max(CHARACTER_CANDIDATES).optional(), avatar: z.array(z.string().uuid()).max(CHARACTER_CANDIDATES).optional(), outfit: z.array(z.string().uuid()).max(CHARACTER_CANDIDATES).optional() }).strict()).default({}),
  /** D014: her idle / action / expression videos being made in AI 创作; each joins her clips when its video is ready. */
  clipJobs: z.array(z.object({ projectId: z.string().uuid(), characterId: z.string().min(1).max(80), purpose: z.enum(['idle', 'action', 'expression']), mood: z.enum(characterMoods).optional(), hint: z.string().max(200).optional(), at: z.string().max(40) }).strict()).max(50).default([]),
  /** When the v1 data was moved over (kept for diagnostics). */
  migratedFrom: z.object({ version: z.literal(1), at: z.string().max(40) }).strict().optional(),
}).strict()
type LibraryFile = z.infer<typeof fileSchema>
export const CHARACTERS_V1 = 'characters.json'
export const CHARACTERS_V2 = 'characters.v2.json'
export const CHARACTERS_BACKUP = 'backup-r027'
const mediaFile = /^media\/[a-f0-9-]{36}\.[a-z0-9]{1,6}$/
/**
 * Character package (.toochar). v2 (R027): each outfit also carries its chat look, and the package carries her own
 * settings — only how she speaks and wakes (never permissions, the user card or memory, D013). v1 still imports.
 */
const packagePrefsSchema = tulingCharacterPrefsSchema.pick({ useWake: true, wakeWords: true, wakeCustom: true, speak: true, greetings: true })
const packageSchema = z.object({
  format: z.literal('toodesktop-character'), version: z.union([z.literal(1), z.literal(2)]), exportedAt: z.string().max(40),
  character: characterSchema,
  outfits: z.array(z.object({ name: z.string().trim().min(1).max(30), assetId: z.string().uuid(), dailies: z.array(z.string().uuid()).max(50), chatIdle: z.array(z.string().uuid()).max(12).optional() }).strict()).max(50),
  prefs: packagePrefsSchema.optional(),
  media: z.array(z.object({ id: z.string().uuid(), file: z.string().regex(mediaFile), name: z.string().max(255) }).strict()).max(400),
}).strict()
const MAX_PACKAGE_ENTRY = 4 * 1024 ** 3

export type CharacterOutfitRecord = { id: string; name: string; assetId: string; dailies: string[] }
export type CharacterLibraryOptions = {
  root: string
  assets: { get(id: string): Asset | undefined; path(id: string): string; importFile(path: string): Promise<Asset>; remove(id: string): Promise<void> }
  outfits: { list(characterId: string): CharacterOutfitRecord[]; add(characterId: string, name: string, assetId: string, dailies: string[]): void; removeAll(characterId: string): void; /** R027: her default outfit's picture follows her cover. */ setArt?(outfitId: string, assetId: string): void }
  /** 图零零's numbers for the list (built in, not stored here), and her outfit ids (chat looks can be set on them). */
  builtin(): { outfits: number; videos: number; outfitIds?: string[] }
  /** D014: 图零零's default-skin picture in the library (imported once), the reference her AI-drawn outfits follow. */
  builtinPicture?(): Promise<string>
  /** The outfit a character wears now (桌面 shows it): the selected one when it is hers, else her first. */
  selectedOutfit?(characterId: string): string | undefined
  /** Before the first v2 write: other files to copy into the backup folder, and states to save there as JSON. */
  backup?: { files?: string[]; states?: Record<string, () => unknown> }
  dialogs: { save(name: string): Promise<string | undefined>; open(): Promise<string[]> }
  draft(input: { name: string; description: string; image?: Asset }): Promise<CharacterDraftCard>
  generation(character: Character, purpose: 'idle' | 'action' | 'expression' | 'daily', mood?: CharacterMood, hint?: string): Promise<string>
  /**
   * 创建角色's AI help: appearance uses the chat model of the current way; image draws with the local picture model and
   * returns the new picture in the library.
   */
  studio?: {
    appearance(input: { name: string; intro: string; persona?: string }): Promise<string>
    /** front: the first reference is a turnaround sheet; draw from its front view (left third) only. */
    image(input: { prompt: string; model: string; aspectRatio: string; resolution: string; background?: 'transparent'; references: string[]; front?: boolean }): Promise<Asset>
  }
  changed(): void
  /** The active character changed or was edited: chat, orb, voice and wake word follow. */
  activated(): void
  /** A character was deleted: her conversation goes too. */
  removed(id: string): void
}

/** A PCM WAV's length in seconds (RIFF/WAVE with fmt and data chunks); undefined for anything else. */
export function wavSeconds(buffer: Buffer): number | undefined {
  if (buffer.length < 44 || buffer.toString('ascii', 0, 4) !== 'RIFF' || buffer.toString('ascii', 8, 12) !== 'WAVE') return undefined
  let at = 12, byteRate = 0, data = 0
  while (at + 8 <= buffer.length) {
    const id = buffer.toString('ascii', at, at + 4), size = buffer.readUInt32LE(at + 4)
    if (id === 'fmt ') { if (buffer.readUInt16LE(at + 8) !== 1) return undefined; byteRate = buffer.readUInt32LE(at + 16) }
    if (id === 'data') { data = Math.min(size, buffer.length - at - 8); break }
    at += 8 + size + (size % 2)
  }
  return byteRate > 0 && data > 0 ? data / byteRate : undefined
}

/** Every asset a character uses, in one place (export, usage checks). */
export function characterAssetIds(c: Character) {
  return [c.source.imageAssetId, c.portraitAssetId, c.avatarAssetId, c.turnaroundAssetId, c.voice.referenceAssetId, ...c.clips.idle, ...c.clips.actions.map(a => a.assetId), ...c.expressions.flatMap(e => [e.clipAssetId, e.voiceAssetId])]
    .filter((id): id is string => !!id)
}

/**
 * The user's characters. 图零零 is built in and never stored here; the others live in characters.json and point
 * at assets in the shared library. A .toochar package carries a character, her outfits and every file they use.
 */
export class CharacterLibrary {
  private data: LibraryFile
  private busy?: string
  /** Pictures being generated now (`${id}:${kind}`): one at a time per slot. */
  private making = new Set<string>()
  private get file() { return join(this.o.root, CHARACTERS_V2) }
  constructor(private o: CharacterLibraryOptions) {
    mkdirSync(o.root, { recursive: true })
    let data: LibraryFile | undefined
    if (existsSync(this.file)) {
      try { data = fileSchema.parse(JSON.parse(readFileSync(this.file, 'utf8'))) }
      catch { renameSync(this.file, this.file + `.unreadable-${Date.now()}`) }   // keep it for diagnostics; v1 is still there to start from
    }
    const fresh = !data
    if (!data) {
      // First start with v2 (or v2 was unreadable): back everything up once, then move the v1 data over.
      this.backupOnce()
      const v1 = join(o.root, CHARACTERS_V1)
      let old: z.infer<typeof v1Schema> | undefined
      if (existsSync(v1)) {
        try { old = v1Schema.parse(JSON.parse(readFileSync(v1, 'utf8'))) }
        catch { copyFileSync(v1, v1 + `.unreadable-${Date.now()}`) }   // a copy for diagnostics; the v1 file itself is never changed
      }
      data = fileSchema.parse(old
        ? { version: 2, active: old.active, characters: old.characters, migratedFrom: { version: 1, at: new Date().toISOString() } }
        : { version: 2, active: BUILTIN_CHARACTER, characters: [] })
    }
    if (data.active !== BUILTIN_CHARACTER && !data.characters.some(c => c.id === data.active)) data.active = BUILTIN_CHARACTER
    this.data = data
    if (fresh) this.write()
  }
  /** The files as they were before R027, copied once into backup-r027 (an existing backup is never overwritten). */
  private backupOnce() {
    const dir = join(this.o.root, CHARACTERS_BACKUP)
    if (existsSync(dir)) return
    const partial = dir + '.partial'
    rmSync(partial, { recursive: true, force: true }); mkdirSync(partial, { recursive: true })
    const files = [join(this.o.root, CHARACTERS_V1), ...(this.o.backup?.files ?? [])]
    files.forEach((file, i) => { if (existsSync(file)) copyFileSync(file, join(partial, `${i}-${basename(file)}`)) })
    for (const [name, state] of Object.entries(this.o.backup?.states ?? {})) {
      try { writeFileSync(join(partial, `${name}.json`), JSON.stringify(state(), null, 2)) } catch { /* a state that cannot be read now is not backed up */ }
    }
    writeFileSync(join(partial, 'README.txt'), `R027 升级前的角色、设置和桌面状态（${new Date().toISOString()}）。\n回到旧数据：退出 TooDesktop，删除 ${CHARACTERS_V2}；旧的 ${CHARACTERS_V1} 一直保留、没有改过。\n`)
    renameSync(partial, dir)
  }
  private write() {
    writeFileSync(this.file + '.partial', JSON.stringify(this.data, null, 2))
    renameSync(this.file + '.partial', this.file)
  }
  private persist() {
    this.write()
    this.o.changed()
  }
  /**
   * Every character has a default outfit (R027: her picture is her first outfit). A character from before R027 with
   * a picture and no outfits gets one made from the picture, once; otherwise her first outfit is the default.
   * Safe to run again: settled characters are skipped (an outfit the user later deletes is not made again).
   */
  ensureDefaultOutfits(): number {
    let made = 0, changed = false
    for (const c of this.data.characters) {
      if (this.data.defaultOutfitsDone.includes(c.id)) continue
      let list = this.o.outfits.list(c.id)
      const picture = c.portraitAssetId ?? c.source.imageAssetId
      if (!list.length && picture && this.o.assets.get(picture)?.kind === 'image') {
        this.o.outfits.add(c.id, '默认服装', picture, [])
        list = this.o.outfits.list(c.id); made++
      }
      if (list[0]) this.data.defaultOutfits[c.id] = list[0].id
      this.data.defaultOutfitsDone.push(c.id); changed = true
    }
    if (changed) this.persist()
    return made
  }

  // ---------- each character's own settings (R027) ----------
  prefs(id: string): TulingCharacterPrefs | undefined { const p = this.data.prefs[id]; return p ? structuredClone(p) : undefined }
  setPrefs(id: string, prefs: TulingCharacterPrefs) {
    if (id !== BUILTIN_CHARACTER && !this.get(id)) return   // she was just deleted
    const next = tulingCharacterPrefsSchema.parse(prefs)
    if (JSON.stringify(next) === JSON.stringify(this.data.prefs[id])) return
    this.data.prefs[id] = next; this.persist()
  }

  // ---------- chat looks (聊天形象 follows the outfit) ----------
  /** Her idle videos now: the worn outfit's own, else her own clips (图零零 without one: her bundled videos). */
  chatIdle(characterId: string): string[] {
    const outfit = this.o.selectedOutfit?.(characterId)
    const own = (outfit ? this.data.outfitLooks[outfit]?.idle ?? [] : []).filter(id => this.o.assets.get(id)?.kind === 'video')
    if (own.length) return own
    return characterId === BUILTIN_CHARACTER ? [] : this.get(characterId)?.clips.idle ?? []
  }
  private builtinOutfits() { return this.o.builtin().outfitIds ?? [] }
  private outfitOwned(characterId: string, outfitId: string) {
    return this.o.outfits.list(characterId).some(o => o.id === outfitId) || (characterId === BUILTIN_CHARACTER && this.builtinOutfits().includes(outfitId))
  }

  /** R027 第四期: a finished 聊天形象 joins the outfit's idle loops (at most 12, the newest kept). */
  addOutfitIdle(characterId: string, outfitId: string, assetId: string) {
    if (!this.outfitOwned(characterId, outfitId)) return
    this.expect(assetId, 'video')
    const idle = [...(this.data.outfitLooks[outfitId]?.idle ?? []).filter(x => x !== assetId), assetId].slice(-12)
    this.data.outfitLooks[outfitId] = characterChatLookSchema.parse({ idle })
    this.persist()
    if (this.data.active === characterId) this.o.activated()
  }

  /** The active user character; undefined = 图零零. */
  active(): Character | undefined { return this.data.characters.find(c => c.id === this.data.active) }
  get(id: string) { return this.data.characters.find(c => c.id === id) }
  /** Assets a character still uses (the library asks before deleting one). */
  usedBy(assetId: string) {
    const names = this.data.characters.filter(c => characterAssetIds(c).includes(assetId)).map(c => c.name)
    for (const [outfit, look] of Object.entries(this.data.outfitLooks)) {
      if (!look.idle.includes(assetId)) continue
      const owner = this.data.characters.find(c => this.o.outfits.list(c.id).some(o => o.id === outfit))
      names.push(owner ? owner.name : '图零零')
    }
    return [...new Set(names)]
  }

  private url(id?: string) { return id ? this.o.assets.get(id)?.url : undefined }
  private summary(c: Character): CharacterSummary {
    const videos = c.clips.idle.length + c.clips.actions.length
    return {
      id: c.id, name: c.name, builtin: false, portrait: this.url(c.portraitAssetId) ?? this.url(c.source.imageAssetId), ...(this.url(c.avatarAssetId) ? { avatar: this.url(c.avatarAssetId) } : {}), greeting: c.card.greeting,
      outfits: this.o.outfits.list(c.id).length, videos, expressions: c.expressions.filter(e => e.clipAssetId || e.voiceAssetId).length, hasVoice: !!(c.voice.referenceAssetId || c.voice.online),
      ready: { persona: !!c.card.persona.trim(), portrait: !!(c.portraitAssetId || c.source.imageAssetId), videos: videos > 0, voice: !!(c.voice.referenceAssetId || c.voice.online) },
    }
  }
  snapshot(): CharactersState {
    const builtin = this.o.builtin()
    const tuling: CharacterSummary = { id: BUILTIN_CHARACTER, name: '图零零', builtin: true, greeting: '', outfits: builtin.outfits, videos: builtin.videos, expressions: 0, hasVoice: true, ready: { persona: true, portrait: true, videos: true, voice: true } }
    return {
      active: this.data.active, ...(this.busy ? { busy: this.busy } : {}), characters: structuredClone(this.data.characters), list: [tuling, ...this.data.characters.map(c => this.summary(c))],
      defaultOutfits: { ...this.data.defaultOutfits }, outfitLooks: structuredClone(this.data.outfitLooks), prefs: structuredClone(this.data.prefs),
      candidates: structuredClone(this.data.candidates),
    }
  }

  async command(c: CharacterCommand): Promise<unknown> {
    switch (c.type) {
      case 'character.save': {
        if (!c.character.disclaimerAccepted) throw new AppError('invalid_request', '请先确认使用声明')
        const existing = c.character.id ? this.get(c.character.id) : undefined
        if (c.character.id === BUILTIN_CHARACTER || (c.character.id && !existing)) throw new AppError('invalid_request', '这个角色不能修改或已被删除')
        if (!existing && this.data.characters.length >= MAX_CHARACTERS) throw new AppError('limit', `最多 ${MAX_CHARACTERS} 个角色`)
        for (const id of [c.character.source.imageAssetId, c.character.portraitAssetId, c.character.avatarAssetId].filter(Boolean) as string[]) this.expect(id, 'image')
        for (const id of [...c.character.clips.idle, ...c.character.clips.actions.map(a => a.assetId), ...c.character.expressions.map(e => e.clipAssetId)].filter(Boolean) as string[]) this.expect(id, 'video')
        for (const id of [c.character.voice.referenceAssetId, ...c.character.expressions.map(e => e.voiceAssetId)].filter(Boolean) as string[]) this.expectVoice(id)
        const next = characterSchema.parse({ ...c.character, id: existing?.id ?? `char-${randomUUID()}`, createdAt: existing?.createdAt ?? new Date().toISOString() })
        this.data.characters = existing ? this.data.characters.map(x => x.id === next.id ? next : x) : [...this.data.characters, next]
        if (!existing) this.data.defaultOutfitsDone.push(next.id)   // only characters from before R027 get one made for them
        this.persist()
        if (this.data.active === next.id) this.o.activated()
        return { id: next.id }
      }
      case 'character.remove': {
        if (c.id === BUILTIN_CHARACTER) throw new AppError('invalid_request', '内置角色不能删除')
        if (!this.get(c.id)) return
        const wasActive = this.data.active === c.id
        this.data.characters = this.data.characters.filter(x => x.id !== c.id)
        if (wasActive) this.data.active = BUILTIN_CHARACTER
        for (const o of this.o.outfits.list(c.id)) delete this.data.outfitLooks[o.id]
        const leftovers = characterImageKinds.flatMap(k => this.data.candidates[c.id]?.[k] ?? [])
        delete this.data.prefs[c.id]; delete this.data.defaultOutfits[c.id]; delete this.data.candidates[c.id]
        this.data.defaultOutfitsDone = this.data.defaultOutfitsDone.filter(x => x !== c.id)
        this.o.outfits.removeAll(c.id)   // her outfits go; their media stays in the library
        this.persist()
        for (const old of leftovers) if (!this.usedBy(old).length) await this.o.assets.remove(old).catch(() => {})   // pictures never chosen
        this.o.removed(c.id)
        if (wasActive) this.o.activated()
        return
      }
      case 'character.activate': {
        if (c.id !== BUILTIN_CHARACTER && !this.get(c.id)) throw new AppError('invalid_request', '这个角色已被删除')
        if (this.data.active === c.id) return
        this.data.active = c.id; this.persist(); this.o.activated()
        return
      }
      case 'character.voice.save': {
        const character = this.get(c.id)
        if (!character) throw new AppError('invalid_request', c.id === BUILTIN_CHARACTER ? '图零零的声音是内置的' : '这个角色已被删除')
        return this.storeVoice(character, Buffer.from(c.wav, 'base64'), c.name)
      }
      case 'character.appearance': {
        const text = (await this.studio().appearance({ name: c.name, intro: c.intro, ...(c.persona ? { persona: c.persona } : {}) })).trim()
        if (!text) throw new AppError('model_output', '模型没有写出外观，请换个说法再试')
        return { text: text.slice(0, 1000) }
      }
      case 'character.image': return this.makeImage(c.id, c.kind, c.appearance, c.model, c.anime, c.kind === 'outfit' ? c.referenceAssetId : undefined)
      case 'character.image.use': return this.useImage(c.id, c.kind, c.assetId)
      case 'character.prefs': {
        if (c.id !== BUILTIN_CHARACTER && !this.get(c.id)) throw new AppError('invalid_request', '这个角色已被删除')
        // The active character's settings belong to the chat (tuling configure), which writes them back here.
        if (this.data.active === c.id) throw new AppError('invalid_request', '当前角色的设置请在聊天设置中修改')
        this.setPrefs(c.id, { ...this.data.prefs[c.id], ...c.prefs })
        return
      }
      case 'character.outfit.look': {
        if (c.id !== BUILTIN_CHARACTER && !this.get(c.id)) throw new AppError('invalid_request', '这个角色已被删除')
        if (!this.outfitOwned(c.id, c.outfitId)) throw new AppError('outfit_missing', '这套装扮不属于这个角色，请刷新后重试')
        for (const id of c.look.idle) this.expect(id, 'video')
        if (c.look.idle.length) this.data.outfitLooks[c.outfitId] = characterChatLookSchema.parse(c.look)
        else delete this.data.outfitLooks[c.outfitId]
        this.persist()
        if (this.data.active === c.id) this.o.activated()
        return
      }
      case 'character.draft': {
        const image = c.imageAssetId ? this.o.assets.get(c.imageAssetId) : undefined
        if (!c.description && !image) throw new AppError('invalid_request', '请填写描述或选择参考图')
        return this.o.draft({ name: c.name, description: c.description, ...(image?.kind === 'image' ? { image } : {}) })
      }
      case 'character.generation': {
        const character = this.get(c.id)
        if (!character) throw new AppError('invalid_request', '请先保存角色')
        if (c.purpose === 'expression' && !c.mood) throw new AppError('invalid_request', '请选择表情')
        const projectId = await this.o.generation(character, c.purpose, c.mood, c.hint)
        // D014: no picking videos by hand; the video made in this project joins her clips by itself (tickClips).
        if (c.purpose !== 'daily') { this.data.clipJobs = [...this.data.clipJobs.filter(j => j.projectId !== projectId), { projectId, characterId: character.id, purpose: c.purpose, ...(c.mood ? { mood: c.mood } : {}), ...(c.hint ? { hint: c.hint } : {}), at: new Date().toISOString() }].slice(-50); this.persist() }
        return { projectId } satisfies CharacterGenerationResult
      }
      case 'character.export': return this.exclusive('正在导出', () => this.export(c.id))
      case 'character.import': return this.exclusive('正在导入', () => this.import(c.paths))
    }
  }
  private studio() {
    if (!this.o.studio) throw new AppError('unavailable', 'AI 帮忙暂不可用，请重启 TooDesktop 后再试')
    return this.o.studio
  }
  /** Her voice from a WAV (uploaded, recorded or designed): 5–30 s, saved into the library as her reference recording. */
  private async storeVoice(character: Character, wav: Buffer, name: string): Promise<CharacterVoiceResult> {
    const seconds = wavSeconds(wav)
    if (seconds === undefined) throw new AppError('invalid_media', '录音格式不对，请换一段重试')
    if (seconds < 5) throw new AppError('invalid_media', '录音太短了，请录 5 秒以上')
    if (seconds > 30.5) throw new AppError('invalid_media', '录音太长了，请控制在 30 秒以内')
    const dir = join(this.o.root, 'voice-' + randomUUID())
    mkdirSync(dir, { recursive: true })
    try {
      const file = join(dir, name.replace(/\.[a-z0-9]{1,6}$/i, '').replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_').slice(0, 50) + '.wav')
      writeFileSync(file, wav)
      const asset = await this.o.assets.importFile(file)
      const current = this.get(character.id) ?? character
      const next = characterSchema.parse({ ...current, voice: { ...current.voice, referenceAssetId: asset.id } })
      this.data.characters = this.data.characters.map(x => x.id === next.id ? next : x)
      this.persist()
      if (this.data.active === next.id) this.o.activated()   // her voice is used from the next sentence
      return { assetId: asset.id, seconds }
    } finally { rmSync(dir, { recursive: true, force: true }) }
  }
  /**
   * A turnaround sheet or a cover from the template (R027). The turnaround follows her reference picture when there is
   * one; the cover follows the turnaround (else the reference picture). The new picture joins her candidates; the oldest
   * candidate beyond CHARACTER_CANDIDATES leaves the library.
   */
  private async makeImage(id: string, kind: CharacterImageKind, appearance: string, model?: string, anime?: boolean, clothes?: string): Promise<CharacterImageResult> {
    // D014 (user 11-22: 剩下的上传入口「也改」): 图零零 gets new outfits drawn too, on her default-skin picture.
    const builtin = id === BUILTIN_CHARACTER
    if (builtin && kind !== 'outfit') throw new AppError('invalid_request', '图零零只能生成新服装')
    if (builtin && !this.o.builtinPicture) throw new AppError('unavailable', '图零零的立绘暂不可用，请重启 TooDesktop 后再试')
    const tulingPicture = builtin ? await this.o.builtinPicture!() : undefined
    const character = builtin ? { name: '图零零', source: { description: '' }, card: { persona: '' }, portraitAssetId: tulingPicture } as unknown as Character : this.get(id)
    if (!character) throw new AppError('invalid_request', '请先保存角色')
    const slot = `${id}:${kind}`
    if (this.making.has(slot)) throw new AppError('busy', '这张图正在生成，请稍候')
    const usable = (x?: string) => x && this.o.assets.get(x)?.kind === 'image' ? x : undefined
    const reference = kind === 'turnaround' ? usable(character.source.imageAssetId)
      : kind === 'outfit' ? usable(character.turnaroundAssetId) ?? usable(character.portraitAssetId) ?? usable(character.source.imageAssetId)
      : kind === 'avatar' ? usable(character.portraitAssetId) ?? usable(character.turnaroundAssetId) ?? usable(character.source.imageAssetId)
      : usable(character.turnaroundAssetId) ?? usable(character.source.imageAssetId)
    if (kind === 'outfit' && !reference) throw new AppError('invalid_request', '先在角色设置里做好 TA 的角色图或三视图，新衣服要照着它画')
    const clothesPicture = usable(clothes)
    if (kind === 'outfit' && !appearance.trim() && !clothesPicture) throw new AppError('invalid_request', '请写一下新衣服的样子，或给一张衣服的参考图')
    if (!reference && !appearance.trim()) throw new AppError('invalid_request', kind === 'cover' ? '请先生成三视图，或填写外观描述' : '请填写外观描述，或上传一张参考图')
    const request = kind === 'outfit'
      ? imageRequest('outfit', { name: character.name, outfit: [appearance.trim(), clothesPicture ? '衣服照第二张参考图' : ''].filter(Boolean).join('；'), anime, withReference: true, ...(model ? { model } : {}) })
      : imageRequest(kind, { name: character.name, appearance, anime, withReference: !!reference, ...(model ? { model } : {}),
        // User 11-22: the full-body picture takes a pose that fits who she is.
        ...(kind === 'cover' && character.card.persona.trim() ? { action: `姿势和神态要符合这个人设：${character.card.persona.replace(/\s+/g, ' ').trim().slice(0, 160)}` } : {}) })
    this.making.add(slot)
    try {
      // User 11-22: the full-body picture follows the turnaround's front view only (its first third), never the whole sheet.
      const front = kind === 'cover' && !!reference && reference === usable(character.turnaroundAssetId)
      const asset = await this.studio().image({ ...request, references: [reference, clothesPicture].filter((x): x is string => !!x), ...(front ? { front: true } : {}) })
      if (!builtin && !this.get(id)) { await this.o.assets.remove(asset.id).catch(() => {}); throw new AppError('invalid_request', '这个角色已被删除') }
      const mine = this.data.candidates[id] ?? {}
      const list = [...(mine[kind] ?? []), asset.id]
      const dropped = list.slice(0, Math.max(0, list.length - CHARACTER_CANDIDATES))
      this.data.candidates[id] = { ...mine, [kind]: list.slice(-CHARACTER_CANDIDATES) }
      this.persist()
      for (const old of dropped) if (!this.usedBy(old).length) await this.o.assets.remove(old).catch(() => {})
      return { assetId: asset.id }
    } finally { this.making.delete(slot) }
  }
  /**
   * D014: a video finished in one of her clip projects becomes her idle loop, a named action or a mood clip; a failed or
   * deleted project is dropped. Called whenever generation changes (with every job), like the 形象 tasks.
   */
  tickClips(jobs: { projectId: string; state: string; outputAssetId?: string; createdAt: string }[]) {
    if (!this.data.clipJobs.length) return
    let changed = false
    for (const job of [...this.data.clipJobs]) {
      const done = jobs.filter(j => j.projectId === job.projectId && j.createdAt >= job.at && j.state === 'succeeded' && j.outputAssetId && this.o.assets.get(j.outputAssetId)?.kind === 'video').sort((a, b) => b.createdAt.localeCompare(a.createdAt))[0]
      const character = this.get(job.characterId)
      if (!character) { this.data.clipJobs = this.data.clipJobs.filter(j => j !== job); changed = true; continue }
      if (!done) continue
      const id = done.outputAssetId!, clips = character.clips
      const next = characterSchema.parse(job.purpose === 'idle' ? { ...character, clips: { ...clips, idle: [...clips.idle.filter(x => x !== id), id].slice(-12) } }
        : job.purpose === 'action' ? { ...character, clips: { ...clips, actions: [...clips.actions.filter(a => a.assetId !== id), { assetId: id, label: (job.hint ?? '').trim().slice(0, 12) || '动作' }].slice(-24) } }
        : { ...character, expressions: [...character.expressions.filter(e => e.mood !== job.mood), { ...(character.expressions.find(e => e.mood === job.mood) ?? {}), mood: job.mood!, clipAssetId: id }] })
      this.data.characters = this.data.characters.map(x => x.id === next.id ? next : x)
      this.data.clipJobs = this.data.clipJobs.filter(j => j !== job)
      changed = true
      if (this.data.active === next.id) this.o.activated()
    }
    if (changed) { this.persist(); this.o.changed() }
  }
  /** 用这个: the turnaround becomes her reference sheet; the cover becomes her picture and her default outfit's art. */
  private useImage(id: string, kind: CharacterImageKind, assetId: string) {
    if (id === BUILTIN_CHARACTER && kind === 'outfit') {   // 图零零's new outfit: saved by the page; it only stops being a candidate
      const mine = this.data.candidates[id]
      if (mine?.outfit) { this.data.candidates[id] = { ...mine, outfit: mine.outfit.filter(x => x !== assetId) }; this.persist() }
      return
    }
    const character = this.get(id)
    if (!character) throw new AppError('invalid_request', '这个角色已被删除')
    this.expect(assetId, 'image')
    // A new outfit's picture is saved as an outfit by the page (desktop.outfit.custom.save); here it only stops being a candidate.
    const next = characterSchema.parse(kind === 'turnaround' ? { ...character, turnaroundAssetId: assetId } : kind === 'cover' ? { ...character, portraitAssetId: assetId } : kind === 'avatar' ? { ...character, avatarAssetId: assetId } : character)
    this.data.characters = this.data.characters.map(x => x.id === id ? next : x)
    const mine = this.data.candidates[id]
    if (mine?.[kind]) this.data.candidates[id] = { ...mine, [kind]: mine[kind]!.filter(x => x !== assetId) }   // a chosen picture is kept for good
    if (kind === 'cover') {
      const own = this.o.outfits.list(id), first = own.find(o => o.id === this.data.defaultOutfits[id]) ?? own[0]
      if (!first) { this.o.outfits.add(id, '默认服装', assetId, []); const made = this.o.outfits.list(id)[0]; if (made) this.data.defaultOutfits[id] = made.id }
      else if (first.assetId !== assetId) this.o.outfits.setArt?.(first.id, assetId)
    }
    this.persist()
    if (this.data.active === id) this.o.activated()
  }
  private expect(id: string, kind: Asset['kind']) {
    const asset = this.o.assets.get(id)
    if (!asset) throw new AppError('asset_missing', '有素材已被删除，请重新选择')
    if (asset.kind !== kind) throw new AppError('invalid_media', `${asset.name} 不是${({ image: '图片', video: '视频', audio: '音频' } as const)[kind]}`)
  }
  /** Voice cloning reads a WAV recording of a few seconds. */
  private expectVoice(id: string) {
    this.expect(id, 'audio')
    const asset = this.o.assets.get(id)!, seconds = (asset.durationMs ?? 0) / 1000
    if (extname(this.o.assets.path(id)).toLowerCase() !== '.wav') throw new AppError('invalid_media', '参考录音需为 WAV 格式')
    if (seconds < 3 || seconds > 30) throw new AppError('invalid_media', '参考录音时长需在 3–30 秒之间')
  }
  private async exclusive<T>(label: string, work: () => Promise<T>) {
    if (this.busy) throw new AppError('busy', `${this.busy}，请稍候`)
    this.busy = label; this.o.changed()
    try { return await work() } finally { this.busy = undefined; this.o.changed() }
  }

  private async export(id: string): Promise<CharacterExportResult> {
    const character = this.get(id)
    if (!character) throw new AppError('invalid_request', id === BUILTIN_CHARACTER ? '内置角色不能导出' : '这个角色已被删除')
    const target = await this.o.dialogs.save(`${character.name}.toochar`)
    if (!target) return { cancelled: true }
    const outfits = this.o.outfits.list(id)
    const looks = (outfitId: string) => this.data.outfitLooks[outfitId]?.idle ?? []
    const ids = new Set([...characterAssetIds(character), ...outfits.flatMap(o => [o.assetId, ...o.dailies, ...looks(o.id)])])
    const media = [...ids].flatMap(assetId => {
      const asset = this.o.assets.get(assetId), path = asset && this.o.assets.path(assetId)
      return asset && path && existsSync(path) ? [{ id: assetId, file: `media/${assetId}${(extname(path) || '.bin').toLowerCase()}`, name: asset.name, path }] : []
    })
    const present = new Set(media.map(m => m.id))
    const keep = (x?: string) => x && present.has(x) ? x : undefined
    const manifest = packageSchema.parse({
      format: 'toodesktop-character', version: 2, exportedAt: new Date().toISOString(),
      // Whoever imports confirms the statement again; references to missing files are dropped.
      character: {
        ...character, disclaimerAccepted: false,
        source: { ...character.source, imageAssetId: keep(character.source.imageAssetId) }, portraitAssetId: keep(character.portraitAssetId), avatarAssetId: keep(character.avatarAssetId), turnaroundAssetId: keep(character.turnaroundAssetId),
        voice: { ...character.voice, referenceAssetId: keep(character.voice.referenceAssetId) },
        clips: { idle: character.clips.idle.filter(x => present.has(x)), actions: character.clips.actions.filter(a => present.has(a.assetId)) },
        expressions: character.expressions.map(e => ({ mood: e.mood, clipAssetId: keep(e.clipAssetId), voiceAssetId: keep(e.voiceAssetId) })),
      },
      outfits: outfits.filter(o => present.has(o.assetId)).map(o => ({ name: o.name, assetId: o.assetId, dailies: o.dailies.filter(d => present.has(d)), ...(looks(o.id).some(x => present.has(x)) ? { chatIdle: looks(o.id).filter(x => present.has(x)) } : {}) })),
      ...(this.data.prefs[id] ? { prefs: packagePrefsSchema.parse(Object.fromEntries(Object.entries(this.data.prefs[id]).filter(([k]) => k in packagePrefsSchema.shape))) } : {}),
      media: media.map(({ id, file, name }) => ({ id, file, name })),
    })
    const zip = new yazl.ZipFile()
    zip.addBuffer(Buffer.from(JSON.stringify(manifest, null, 2)), 'character.json')
    for (const m of media) zip.addFile(m.path, m.file, { compress: !/\.(mp4|webm|mov|png|jpe?g|webp|mp3|m4a|aac|ogg|flac)$/i.test(m.file) })
    zip.end()
    const partial = target + '.partial'
    try { await pipeline(zip.outputStream, createWriteStream(partial)); renameSync(partial, target) }
    catch (error) { rmSync(partial, { force: true }); throw error }
    return { cancelled: false, path: target, files: media.length }
  }

  private async import(given?: string[]): Promise<CharacterImportResult> {
    const paths = given?.length ? given : await this.o.dialogs.open()
    const added: string[] = []
    for (const path of paths) added.push(await this.importOne(path))
    return { added }
  }
  private async importOne(path: string) {
    if (this.data.characters.length >= MAX_CHARACTERS) throw new AppError('limit', `最多 ${MAX_CHARACTERS} 个角色`)
    const temp = join(this.o.root, 'import-' + randomUUID()), imported: string[] = []
    let zip: yauzl.ZipFile | undefined
    try {
      zip = await new Promise<yauzl.ZipFile>((yes, no) => yauzl.open(path, { lazyEntries: true, autoClose: false, validateEntrySizes: true }, (e, z) => e || !z ? no(e ?? Error('无法打开')) : yes(z)))
      const archive = zip
      const entries = await new Promise<yauzl.Entry[]>((yes, no) => {
        const list: yauzl.Entry[] = []
        archive.on('error', no); archive.once('end', () => yes(list))
        archive.on('entry', (e: yauzl.Entry) => { if (list.length > 500) { no(new AppError('invalid_package', '角色包内容过多')); return } list.push(e); archive.readEntry() })
        archive.readEntry()
      })
      const read = (e: yauzl.Entry) => new Promise<Readable>((yes, no) => archive.openReadStream(e, (err, s) => err || !s ? no(err ?? Error('无法读取')) : yes(s)))
      const json = entries.find(e => e.fileName === 'character.json')
      if (!json || json.uncompressedSize > 2_000_000) throw new AppError('invalid_package', '不是有效的角色包')
      const chunks: Buffer[] = []
      for await (const chunk of await read(json)) chunks.push(chunk as Buffer)
      const manifest = packageSchema.parse(JSON.parse(Buffer.concat(chunks).toString('utf8')))
      const map = new Map<string, string>()
      for (const m of manifest.media) {
        const entry = entries.find(e => e.fileName === m.file)
        if (!entry) continue
        if (entry.uncompressedSize > MAX_PACKAGE_ENTRY) throw new AppError('invalid_package', '角色包里有过大的文件')
        // The library names an asset after its file: write it under its original name, made safe.
        const base = m.name.replace(/\.[a-z0-9]{1,6}$/i, '').replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_').trim().slice(0, 80) || 'media'
        const dir = join(temp, m.id); mkdirSync(dir, { recursive: true })
        const file = join(dir, base + extname(m.file))
        await pipeline(await read(entry), createWriteStream(file))
        const asset = await this.o.assets.importFile(file)
        imported.push(asset.id); map.set(m.id, asset.id)
      }
      const id = (x?: string) => x ? map.get(x) : undefined
      const c = manifest.character
      const character = characterSchema.parse({
        ...c, id: `char-${randomUUID()}`, createdAt: new Date().toISOString(), disclaimerAccepted: true,
        name: this.data.characters.some(x => x.name === c.name) ? `${c.name.slice(0, 16)}（导入）` : c.name,
        source: { ...c.source, imageAssetId: id(c.source.imageAssetId) }, portraitAssetId: id(c.portraitAssetId), avatarAssetId: id(c.avatarAssetId), turnaroundAssetId: id(c.turnaroundAssetId),
        voice: { ...c.voice, referenceAssetId: id(c.voice.referenceAssetId) },
        clips: { idle: c.clips.idle.flatMap(x => id(x) ? [id(x)!] : []), actions: c.clips.actions.flatMap(a => id(a.assetId) ? [{ ...a, assetId: id(a.assetId)! }] : []) },
        expressions: c.expressions.map(e => ({ mood: e.mood, clipAssetId: id(e.clipAssetId), voiceAssetId: id(e.voiceAssetId) })).filter(e => e.clipAssetId || e.voiceAssetId),
      })
      this.data.characters = [...this.data.characters, character]
      this.data.defaultOutfitsDone.push(character.id)
      // Her settings from the package (v2); wake words that only followed her name start from her new name instead.
      if (manifest.prefs) { const prefs = { ...manifest.prefs }; if (!prefs.wakeCustom) { delete prefs.wakeWords; delete prefs.wakeCustom } if (Object.keys(prefs).length) this.data.prefs[character.id] = tulingCharacterPrefsSchema.parse(prefs) }
      this.persist()
      for (const o of manifest.outfits) {
        if (!id(o.assetId)) continue
        this.o.outfits.add(character.id, o.name, id(o.assetId)!, o.dailies.flatMap(d => id(d) ? [id(d)!] : []))
        const idle = (o.chatIdle ?? []).flatMap(x => id(x) ? [id(x)!] : [])
        const added = this.o.outfits.list(character.id).at(-1)
        if (idle.length && added) this.data.outfitLooks[added.id] = characterChatLookSchema.parse({ idle })
      }
      const first = this.o.outfits.list(character.id)[0]
      if (first) this.data.defaultOutfits[character.id] = first.id
      this.persist()
      return character.name
    } catch (error) {
      for (const assetId of imported) await this.o.assets.remove(assetId).catch(() => {})   // nothing half-imported stays behind
      if (error instanceof AppError) throw error
      throw new AppError('invalid_package', error instanceof z.ZodError ? '角色包格式不正确或版本不兼容' : '角色包读取失败')
    } finally { zip?.close(); rmSync(temp, { recursive: true, force: true }) }
  }
}
