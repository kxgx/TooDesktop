import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { builtinPrefKeys, characterPrefKeys, tulingSettingsSchema, type TulingCharacterPrefs, type TulingClips, type TulingCommand, type TulingCue, type TulingMessage, type TulingReply, type TulingHardware, type TulingMemory, type TulingMemoryNote, type TulingSettings, type TulingSpeech, type TulingState } from '../contracts/tuling.ts'
import type { AssistantOverview, AssistantSession, AssistantUpdate } from '../contracts/assistant.ts'
import type { Command } from '../contracts/index.ts'
import type { ModelRouter } from '../ai/model-router.ts'
import type { TooVoiceEngine, VoiceEvent } from '../ai/too-voice.ts'
import type { SmallChatModel } from '../ai/small-llm.ts'
import type { VoiceClone } from '../ai/voice-clone.ts'
import type { CharacterCard, CharacterMood } from '../contracts/characters.ts'
import { asksAboutPast, CharacterMemory, dayOf, diaryPrompt, duePrompt, explicitMemory, extractionPrompt, forUser, fromUser, memoryPrompt, parseDiary, parseOps, parseTidy, recallMark, relatedEvents, reviewSet, searchPast, tidyPrompt, worthRecalling, type Memory, type MemoryNote } from './character-memory.ts'
import { cosine, EMBED_QUERY, EmbeddingModel } from '../ai/embedding.ts'
import { cardPrompt, expressionPrompt, markText, parseCharacterCard, sentenceExpression, timeStamp, userPrompt, withoutExpressionTags, withoutPartialTag, withoutTimeStamp } from './character-prompt.ts'

/** The active character as the chat needs it (undefined = 图零零, built in). */
export type ChatCharacter = {
  id: string; name: string; card: CharacterCard; portrait?: string; /** R057: her own avatar picture. */ avatar?: string
  idle: { assetId: string; url: string; durationMs: number }[]
  actions: { assetId: string; label: string; url: string; durationMs: number }[]
  /** Expressions with material: a video to play and / or a voice recording to clone while saying such a line. */
  expressions: { mood: CharacterMood; clip?: { assetId: string; url: string; durationMs: number }; voicePath?: string }[]
  /** Her own voice: a recording to clone locally, or the online provider's voice name. */
  voicePath?: string; onlineVoice?: string
}
import { desktopPersona, personaPresets } from './tuling-persona.ts'
import { applyPrefs, BUILTIN_PREFS_ID, hasCharacterPrefs, pickPrefs, seedPrefs, wakeWordsFor } from './character-prefs.ts'
import { AppError } from './store.ts'
import { importModels, type ImportResult } from '../ai/model-import.ts'
import { LocalModelDownloads, planDownloads, recommendedDownloads } from '../ai/model-download.ts'
import { Hold } from '../ai/local-image.ts'
import { importModelPack, isModelPack } from '../ai/model-pack.ts'
import { synthesizeOnline, transcribeOnline } from '../ai/online-voice.ts'
import type { TulingOnlineSpeech } from '../contracts/tuling.ts'

type Catalog = { idle: Clip[]; sleep?: Clip; wake?: Clip; actions: (Clip & { label: string; describe: string })[]; keywords: (Clip & { keywords: string[]; reply: string })[] }
type Clip = { id: string; file: string; start: number; end: number; /** A library video (user characters) instead of a bundled file. */ url?: string; /** R045: cross-fade into the next clip over its last seconds. */ fade?: number }
type Action = Clip & { label: string; describe: string; url?: string; custom?: boolean }
/** A conversation quiet this long gets its diary entry (R040 phase two). */
const DIARY_QUIET = 30 * 60_000
/** Local chat + voice models leave memory after this long without chatting (they load again in the background). */
/** Tools that change something on the computer: confirm mode asks the user before each of these. */
const actingTools = new Set(['game_launch', 'wallpaper_apply', 'write', 'edit', 'powershell', 'bash'])
const IDLE_UNLOAD_MS = 10 * 60_000

export type TulingAgent = { command(command: Extract<Command, { type: `assistant.${string}` }>): Promise<unknown>; overview(): AssistantOverview; clearHistory(sessionId: string): Promise<void>; close(): Promise<void> }

const defaultPersona = desktopPersona
const rules = '你出现在用户电脑上，以视频形象和语音陪伴用户聊天。回答会被直接念出来：只说口语，不要列表、Markdown、表情符号或括号里的动作描写；平时一到三句话。'
const localName = '图零零本地模型'

/**
 * 图零零 voice / video chat, carried over from G1Studio without the robot:
 * listen — wake word, sentence detection and recognition in too-voice;
 * think  — Pi (packages/agent): context compaction and tools come with it; the model is the bundled local one
 *          (本地) or the user's own online connection (在线);
 * speak  — Pi streams the reply, each finished sentence is synthesized and queued for the page right away;
 * act    — idle / sleeping / wake / action / keyword clips are cued for the page's video stage, actions through
 *          Pi's play_action tool.
 */
export class TulingChat {
  private settings: TulingSettings
  private catalog: Catalog
  private sessionId?: string
  /** Long-term memory, one file per character. */
  private memory: CharacterMemory
  private memoryRevision = 0
  /** Memories recalled in the last few turns are not brought up again right away. */
  private recalled: string[][] = []
  private extractDue = false; private extracting = false; private lookBackTimer?: NodeJS.Timeout
  /** The user asked her to remember or forget something: look back right after this reply. */
  private explicitDue = false
  /** What was said on the orb lately (the orb keeps its own conversation; its talk goes into the same memory). */
  private orbLines: { role: 'user' | 'assistant'; text: string; at: number }[] = []
  /** The memory the user removed last in 记忆, for 撤销. */
  private lastRemoved?: { who: string; memory: Memory }
  /** Whose conversation is loaded (to write her diary when switching to someone else). */
  private loadedWho = ''
  private diaryTimer?: NodeJS.Timeout; private writingDiary = false; private tidying = false
  /** Phase three: the local embedding model for recall by meaning (only when its file is in models/embed). */
  private embedder?: EmbeddingModel
  /** The persona must be rebuilt (memories changed) once the current reply is over. */
  private personaStale = false
  /** The gist of a conversation that outgrew the model's context, carried into the next one. */
  private carry?: string
  private greeting = false
  private get who() { return this.o.character()?.id ?? 'tuling' }
  /** Each character has her own conversation; 图零零 keeps the original file. */
  private sessionFile() { const c = this.o.character(); return join(this.o.root, c ? `session-${c.id}.json` : 'session.json') }
  private agent?: TulingAgent
  private messages: TulingMessage[] = []
  /** Lines shown without going through Pi (prepared keyword / direct-action replies). */
  private local: TulingMessage[] = []
  private value: Omit<TulingState, 'messages' | 'settings' | 'rev' | 'voiceKeys' | 'character' | 'memory'>
  private turn?: { id: string; known: Set<string>; taskId?: string; spoken: number; pending: string; timer?: NodeJS.Timeout; replyIds?: Set<string>; text: string; fresh?: boolean }
  private speaking = new Set<string>()
  private lastUse = Date.now()
  private idleTimer?: NodeJS.Timeout
  private replyDone = true
  private seq = 0
  private sayChain: Promise<void> = Promise.resolve()
  /** The message just sent, until Pi's history contains it. */
  private pendingUser?: TulingMessage
  /** Sentences queued for synthesis that have not reached the speech list yet. */
  private saying = 0
  private generation = 0

  constructor(private o: {
    root: string; clipsRoot: string; router: ModelRouter; small: SmallChatModel; voice: TooVoiceEngine; clone: VoiceClone
    agent(persona: string): TulingAgent
    /** The active character; undefined = 图零零. */
    character(): ChatCharacter | undefined
    /** R027: idle videos of the outfit 图零零 wears (empty = her bundled chat videos). */
    builtinIdle?(): { assetId: string; url: string; durationMs: number }[]
    /** R027: a key of the active character's chat look (character + worn outfit's idle videos). */
    look?(): string
    /** Each character's own settings (R027), kept by the character library; absent = one set for everyone (tests). */
    prefs?: { get(id: string): TulingCharacterPrefs | undefined; set(id: string, prefs: TulingCharacterPrefs): void }
    /** The shared asset library (custom actions are the user's own videos); undefined when the file is gone. */
    asset(id: string): { url: string; durationMs: number | null; kind: string } | undefined
    modelsDir: string; openFolder(path: string): Promise<void>
    /** Local video generation's data folder (model packs may carry H3), and what to refresh after they do. */
    generationRoot: string; generationImported(): Promise<void>
    /** Ask the user for model files (file dialog); [] when cancelled. */
    pickModelFiles(): Promise<string[]>
    hardware(): Promise<TulingHardware>
    /** R060 本地生图: whether it can run (models in models/image, GPU memory, bundled engine). */
    localImage?: { status(): Promise<NonNullable<TulingState['localImage']>> }
    /** Protects the online speech API keys at rest (the same system key protection as the model connections). */
    secrets: { encrypt(value: string): string; decrypt(value: string): string }
    /** A short recording of her voice, used to try the online speech recognition. */
    sampleRecording: string
    fetch?: typeof fetch
    changed(state: TulingState): void; report(error: unknown): void
  }) {
    mkdirSync(o.root, { recursive: true })
    this.memory = new CharacterMemory(join(o.root, 'memory'))
    const file = join(o.root, 'settings.json')
    const saved = existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : undefined
    if (saved) { delete saved.reminders; delete saved.devKeywords } // from removed test features
    if (saved && saved.setupDone === undefined) saved.setupDone = true   // set up before the first-run setup existed
    this.settings = tulingSettingsSchema.parse(saved ?? { version: 1, mode: 'local', modelId: 'local', useWake: true, wakeWords: ['图零零', '你好图零零'], speak: true })
    // The settings file holds what the active character had when TooDesktop last ran: her record wins from now on.
    this.settings = this.characterSettings(true)
    try { const id = JSON.parse(readFileSync(this.sessionFile(), 'utf8')).id; if (typeof id === 'string' && /^[a-f0-9-]{36}$/.test(id)) this.sessionId = id } catch { /* new conversation */ }
    this.catalog = existsSync(join(o.clipsRoot, 'clips.json')) ? JSON.parse(readFileSync(join(o.clipsRoot, 'clips.json'), 'utf8')) : { idle: [], actions: [], keywords: [] }
    // 图零零's chat videos are not part of the open-source repository: keep only the clips whose files are present.
    const present = (clip?: Clip) => !!clip && existsSync(join(o.clipsRoot, clip.file))
    this.catalog = { ...this.catalog, idle: this.catalog.idle.filter(present), actions: this.catalog.actions.filter(present), keywords: this.catalog.keywords.filter(present), sleep: present(this.catalog.sleep) ? this.catalog.sleep : undefined, wake: present(this.catalog.wake) ? this.catalog.wake : undefined }
    this.value = { phase: 'off', listening: false, partial: '', cue: this.cueFor('idle'), speech: [], engine: { ready: o.voice.available, missing: o.voice.available ? [] : ['本地语音组件'] } }
    // Free the local models' memory when she has not been used for a while; opening the chat page loads them again.
    this.idleTimer = setInterval(() => this.unloadIdle(), 60_000); this.idleTimer.unref?.()
    void this.refreshLocalImage()
  }

  // ---------- permission ----------
  /** Pi tools for the next turn: chat only = body language; otherwise the desktop, games, files and PowerShell. */
  private tools() {
    const actions = this.actionList.length ? ['play_action' as const] : []
    // The bundled local model is too small to drive tools reliably: it always just chats.
    if (this.settings.permission === 'chat' || this.settings.mode === 'local') return actions
    return [...actions, 'games_list' as const, 'game_launch' as const, 'desktop_status' as const, 'assets_search' as const, 'wallpaper_apply' as const, 'generation_status' as const, 'read' as const, 'grep' as const, 'find' as const, 'ls' as const, 'write' as const, 'edit' as const, 'powershell' as const]
  }
  private pendingConfirm?: { id: string; answer(allow: boolean): void }
  /** Pi asks before running a tool. confirm mode shows the request in the chat for yes / no (declined after 3 minutes). */
  confirmTool(request: { tool: string; label: string; summary: string }, signal: AbortSignal): Promise<boolean> {
    if (this.settings.permission === 'chat' || this.settings.mode === 'local') return Promise.resolve(false)
    if (this.settings.permission === 'full') return Promise.resolve(true)
    if (!actingTools.has(request.tool)) return Promise.resolve(true)
    this.pendingConfirm?.answer(false)
    if (this.turn) clearTimeout(this.turn.timer)   // waiting for the user is not the model being silent
    const id = randomUUID()
    return new Promise(resolve => {
      const answer = (allow: boolean) => {
        if (this.pendingConfirm?.id !== id) return
        this.pendingConfirm = undefined; this.value.confirm = undefined; clearTimeout(timer); signal.removeEventListener('abort', cancel); this.emit(); resolve(allow)
      }
      const cancel = () => answer(false), timer = setTimeout(cancel, 3 * 60_000)
      signal.addEventListener('abort', cancel, { once: true })
      this.pendingConfirm = { id, answer }; this.value.confirm = { id, label: request.label, summary: request.summary }; this.emit()
    })
  }

  // ---------- state ----------
  snapshot(): TulingState {
    // While she is answering, the growing reply is shown once, as the live bubble (partial); Pi's copy of it joins
    // the history when the turn ends. Showing both made every answer appear twice while it streamed.
    const streaming = this.turn?.replyIds
    const pending = this.pendingUser
    if (pending && (this.messages.some(m => m.role === 'user' && m.text === pending.text && m.at >= pending.at - 5000) || this.local.some(m => m.role === 'user' && m.text === pending.text && m.at >= pending.at - 5000))) this.pendingUser = undefined
    const all = [...this.messages.filter(m => !streaming?.has(m.id)), ...this.local, ...(this.pendingUser ? [this.pendingUser] : [])].sort((a, b) => a.at - b.at).slice(-80)
    const keys = this.voiceKeys()
    const ch = this.o.character()
    const look = this.o.look?.() ?? ''
    const character = ch ? { id: ch.id, name: ch.name, greeting: ch.card.greeting, look, ...(ch.portrait ? { portrait: ch.portrait } : {}), ...(ch.avatar ? { avatar: ch.avatar } : {}) } : { id: 'tuling', name: '图零零', greeting: '', look }
    // “TA 记住了…” notes show among this page's messages (from its first message on).
    const m = this.memory.overview(this.who, all[0]?.at)
    const notes = m.enabled && m.receipts ? m.notes.slice(-6).map(noteView).filter(n => n.lines.length) : []
    const memory = { count: m.count, revision: this.memoryRevision, enabled: m.enabled, receipts: m.receipts, intro: m.enabled && !m.introduced, notes }
    return { ...structuredClone(this.value), character, memory, rev: ++this.rev, messages: all, settings: structuredClone(this.settings), voiceKeys: { asr: !!keys.asr, tts: !!keys.tts } }
  }
  // ---------- online speech ----------
  private voiceKeys(): { asr?: string; tts?: string } { try { return JSON.parse(readFileSync(join(this.o.root, 'voice-keys.json'), 'utf8')) } catch { return {} } }
  private voiceKey(which: 'asr' | 'tts') { const sealed = this.voiceKeys()[which]; if (!sealed) return undefined; try { return this.o.secrets.decrypt(sealed) } catch { throw Error('在线语音的密钥无法读取，请在设置 → 运行方式里重新填写') } }
  /** The speech service the user set up (设置 → 运行方式). */
  private speech(which: 'asr' | 'tts'): TulingOnlineSpeech { return this.settings[which] }
  private speechKey(which: 'asr' | 'tts') { return this.voiceKey(which) }
  private speechFetch() { return this.o.fetch }
  private saveVoiceKey(which: 'asr' | 'tts', key: string) {
    const keys = this.voiceKeys(), file = join(this.o.root, 'voice-keys.json')
    if (key.trim()) keys[which] = this.o.secrets.encrypt(key.trim()); else delete keys[which]
    writeFileSync(file + '.partial', JSON.stringify(keys), { mode: 0o600 }); renameSync(file + '.partial', file)
  }
  /** 让 AI 帮我写: the chat model turns a rough idea into a full persona; the user edits it before saving. */
  private async draftPersona(idea: string) {
    const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
    const result = await this.o.router.chat({ maxTokens: Math.min(1500, profile.maxTokens), tools: [], messages: [
      { role: 'system', content: '你是角色设定写手。根据用户给的方向，为“图零零”写一段角色设定。图零零是住在用户电脑桌面里、以视频形象和语音陪伴用户的女孩。用第二人称写（“你是图零零……”），200 到 400 字，写清：性格、说话方式和口头禅、和用户的关系、什么时候认真起来、不做什么。她的回答会被念出来，所以要求她只说口语，不用列表、表情符号或括号动作。只输出设定正文，不要标题和解释。' },
      { role: 'user', content: idea },
    ] }, profile, AbortSignal.timeout(120_000), () => {}, () => {})
    const text = result.text.replace(/<think>[\s\S]*?<\/think>/g, '').trim()
    if (!text) throw Error('模型没有写出内容，请换个说法再试')
    return text.slice(0, 4000)
  }
  /**
   * R039 说需求，AI 帮你写: a picture or video prompt from what the user wants, with the chat model of the current way.
   */
  private async draftPrompt(kind: 'image' | 'video', need: string, current?: string) {
    const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
    const rules = kind === 'video'
      ? '你是短视频提示词写手，为 4 到 15 秒的视频生成模型写中文提示词。根据用户用大白话说的需求，写一段 60 到 200 字的画面描述：主体是谁和外观、按先后顺序发生的动作、镜头（景别、机位、怎么动）、光线和氛围、画面风格。只写画面里看得见的东西，不写对白、字幕和音乐，不用列表、标题和引号。如果给了现在的描述，就在它的基础上按要求改。只输出提示词正文。'
      : '你是图片提示词写手，为图片生成模型写中文提示词。根据用户用大白话说的需求，写一段 60 到 200 字的画面描述：画面主体和外观细节、姿势和表情、背景环境、构图和景别、光线、画面风格（例如写实摄影、二次元插画）。只写画面里看得见的东西，不用列表、标题和引号。如果给了现在的描述，就在它的基础上按要求改。只输出提示词正文。'
    const result = await this.o.router.chat({ maxTokens: Math.min(800, profile.maxTokens), tools: [], messages: [
      { role: 'system', content: rules },
      { role: 'user', content: current?.trim() ? `现在的描述：${current.trim()}\n要求：${need}` : need },
    ] }, profile, AbortSignal.timeout(90_000), () => {}, () => {})
    const text = result.text.replace(/<think>[\s\S]*?<\/think>/g, '').replace(/^["“「]|["”」]$/g, '').trim()
    if (!text) throw Error('模型没有写出内容，请换个说法再试')
    return text.slice(0, 2000)
  }
  /**
   * 角色卡 from a name, a description and (when the chat model can see pictures) her picture: persona, greeting
   * and example exchanges in fixed sections, parsed here. The user reviews everything before saving.
   */
  /**
   * R027 外观描述: what she looks like (face, hair, eyes, figure, clothes) in one short paragraph for the picture
   * templates, from her name, intro and persona, with the chat model of the current way.
   */
  async draftAppearance(input: { name: string; intro: string; persona?: string }) {
    const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
    const result = await this.o.router.chat({ maxTokens: Math.min(600, profile.maxTokens), tools: [], messages: [
      { role: 'system', content: '你是角色造型师。根据角色的名字、介绍和设定，写一段 60 到 150 字的外观描述，给图片生成模型用：性别和年龄感、脸和五官特点、发型和发色、发饰、眼睛颜色、身材、整套服装（上衣、下装、鞋）和配饰。只写看得见的外观，不写性格、背景和动作；如果资料里是已有作品的角色，按原作的造型写。只输出描述本身。' },
      { role: 'user', content: `角色名：${input.name}\n介绍：${input.intro || '（无）'}${input.persona ? `\n设定：${input.persona.slice(0, 2000)}` : ''}` },
    ] }, profile, AbortSignal.timeout(90_000), () => {}, () => {})
    return result.text.replace(/<think>[\s\S]*?<\/think>/g, '').replace(/^["“「]|["”」]$/g, '').trim().slice(0, 1000)
  }
  async draftCharacter(input: { name: string; description: string; imagePath?: string }): Promise<{ persona: string; greeting: string; examples: { user: string; reply: string }[] }> {
    const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
    const image = input.imagePath && profile.vision && existsSync(input.imagePath) ? readFileSync(input.imagePath) : undefined
    const result = await this.o.router.chat({ maxTokens: Math.min(2000, profile.maxTokens), tools: [], messages: [
      { role: 'system', content: '你是角色设定作者。为一个住在用户电脑桌面上、以视频形象和语音陪伴用户的角色写角色卡。严格按以下格式输出，不要输出其他内容：\n【设定】\n用第二人称（“你是……”）写 200 到 400 字：身份背景、性格、说话方式和口头禅、与用户的关系、认真起来的时候、不做的事。她的回答会被念出来，所以要求她只说口语，不用列表、表情符号或括号动作。\n【开场白】\n一句她第一次见到用户时说的话，30 字以内。\n【示例】\n三组对话，每组两行：\n用户：……\n她：……' },
      { role: 'user', content: `角色名：${input.name}\n${input.description ? '描述：' + input.description : '描述：根据图片中的形象来写'}`, ...(image ? { images: [{ data: image.toString('base64'), mimeType: 'image/png' as const }] } : {}) },
    // R057: a local model may load first and the card is long; 6 minutes before giving up (the item can be made again).
    ] }, profile, AbortSignal.timeout(360_000), () => {}, () => {})
    const card = parseCharacterCard(result.text)
    if (!card.persona) throw new AppError('model_output', '模型没有写出设定，请调整描述后重试')
    return card
  }
  // ---------- memory and greetings ----------
  /**
   * What she remembers changed. Her prompt carries a snapshot taken when this page's conversation started: what a
   * look-back adds is already in the conversation, so the snapshot (and the model service's prompt cache) stays.
   * Only the user's own changes in 记忆 (edit, remove, pin, clear, the switch, undo) rebuild it.
   */
  private memoryChanged(rebuild = true) { this.memoryRevision++; if (rebuild) this.refreshPersona(); else this.emit() }
  /** The always-present part of her prompt, when memory is on for her. */
  private remembered() { return this.memory.options(this.who).enabled ? memoryPrompt(this.memory.list(this.who), undefined, this.memory.relationship(this.who)) : '' }
  /**
   * A turn on the orb (its own conversation, Companion's onExchange): counted towards the next look-back like a chat
   * message. A turn of a character that is no longer active (switched meanwhile) is not put into someone else's memory.
   */
  rememberExchange(characterId: string, user: string, reply: string, via: MemoryNote['via'] = 'orb') {
    const who = this.who
    if (characterId !== who || !this.memory.options(who).enabled || !user.trim()) return
    const at = Date.now()
    this.orbLines = [...this.orbLines, { role: 'user' as const, text: user.trim().slice(0, 2000), at }, ...(reply.trim() ? [{ role: 'assistant' as const, text: reply.trim().slice(0, 2000), at: at + 1 }] : [])].slice(-24)
    this.scheduleDiary()
    const asked = explicitMemory.test(user)
    if (!this.memory.counted(who) && !asked) return
    this.extractDue = true; if (asked) this.explicitDue = true
    this.scheduleLookBack(via)
  }
  private scheduleLookBack(via: MemoryNote['via'] = 'chat') {
    clearTimeout(this.lookBackTimer)
    this.lookBackTimer = setTimeout(() => void this.lookBack(via), this.explicitDue ? 1500 : 20_000); this.lookBackTimer.unref?.()
  }
  /** Rebuild her prompt (it carries what she remembers) — now, or right after the current reply. */
  private refreshPersona() {
    if (this.turn || this.speaking.size || this.saying) { this.personaStale = true; return }
    this.personaStale = false
    if (this.agent) { const old = this.agent; this.agent = undefined; void old.close().catch(() => {}) }
    this.emit()
  }
  private transcript(limit: number, orb = false) {
    return [...this.messages, ...this.local, ...(orb ? this.orbLines : [])].filter(m => m.text.trim()).sort((a, b) => a.at - b.at).slice(-limit)
      .map(m => `${m.role === 'user' ? '用户' : '角色'}：${m.text}`).join('\n')
  }
  /**
   * Every few messages, when the chat is quiet (or right away when the user said 记住 / 忘掉): what is worth
   * remembering, as add / update / delete against the related memories only (not the whole store).
   */
  private async lookBack(via: MemoryNote['via'] = 'chat') {
    if (this.extracting || this.turn) return
    const who = this.who
    if (!this.memory.options(who).enabled) { this.extractDue = false; this.explicitDue = false; return }
    const recent = this.transcript(24, true)
    if (!recent) return
    this.extracting = true; this.extractDue = false; this.explicitDue = false
    try {
      const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
      const today = `${dayOf()}（${timeStamp().replace(/^\[现在 |\] $/g, '')}）`
      const known = reviewSet(this.memory.list(who), recent).map((memory, i) => ({ ref: 'm' + (i + 1), memory }))
      const result = await this.o.router.chat({ maxTokens: Math.min(1200, profile.maxTokens), tools: [], messages: [
        { role: 'system', content: extractionPrompt(today, known) },
        { role: 'user', content: recent },
      ] }, profile, AbortSignal.timeout(120_000), () => {}, () => {})
      if (who !== this.who) return   // she was switched meanwhile
      const note = this.memory.apply(who, parseOps(result.text), new Map(known.map(k => [k.ref, k.memory.id])), via)
      if (note) this.memoryChanged(false)
    } catch (error) { this.o.report(error) } finally {
      this.extracting = false
      // The user asked again (记住 / 忘掉) while this one ran: look back once more.
      if (this.explicitDue && !this.turn) this.scheduleLookBack(via)
    }
  }
  /** She says hello first when the user comes back after a while (4 hours, or the first time today; twice a day at most). */
  private async greet() {
    if (!this.settings.greetings || this.greeting || this.turn || this.speaking.size || this.saying) return
    const all = [...this.messages, ...this.local], last = all.reduce((t, m) => Math.max(t, m.at), 0)
    if (!last) return   // a first conversation opens with her card's greeting instead
    const now = new Date(), day = `${now.getFullYear()}-${now.getMonth() + 1}-${now.getDate()}`
    const lastDay = new Date(last), sameDay = lastDay.getFullYear() === now.getFullYear() && lastDay.getMonth() === now.getMonth() && lastDay.getDate() === now.getDate()
    if (sameDay && now.getTime() - last < 4 * 3600_000) return
    if (this.memory.greetings(this.who, day) >= 2) return
    this.greeting = true
    const who = this.who, generation = this.generation
    try {
      const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
      const result = await this.o.router.chat({ maxTokens: Math.min(200, profile.maxTokens), tools: [], messages: [
        { role: 'system', content: this.identity({ user: true }) + (this.memory.options(who).enabled ? duePrompt(this.memory.list(who), dayOf(now)) : '') + '\n' + rules + `\n现在是${timeStamp(now).replace(/^\[现在 |\] $/g, '')}。用户隔了一段时间回来，刚打开和你的聊天。用一句话（30 字以内）先打个招呼：可以自然地提到现在的时间、上次聊到的事或你们的约定，最多问一个问题。只输出这句话。` },
        { role: 'user', content: '最近的对话：\n' + this.transcript(8) },
      ] }, profile, AbortSignal.timeout(90_000), () => {}, () => {})
      const line = withoutExpressionTags(result.text.replace(/<think>[\s\S]*?<\/think>/g, '')).trim().split('\n')[0].replace(/^[“"]|[”"]$/g, '').slice(0, 80)
      if (!line || who !== this.who || generation !== this.generation || this.turn) return   // the user spoke first
      this.memory.greetings(who, day, true)
      this.local.push({ id: randomUUID(), role: 'assistant', text: line, at: Date.now() })
      this.replyDone = true; this.emit()
      await this.say(line, generation)
    } catch (error) { this.o.report(error) } finally { this.greeting = false }
  }
  /** A character was deleted: her conversation is cleared too. */
  async forgetCharacter(id: string) {
    const file = join(this.o.root, `session-${id}.json`)
    try {
      const sessionId = JSON.parse(readFileSync(file, 'utf8')).id
      if (typeof sessionId === 'string' && /^[a-f0-9-]{36}$/.test(sessionId)) await this.engine.clearHistory(sessionId).catch(error => this.o.report(error))
    } catch { /* she never talked */ }
    rmSync(file, { force: true })
    this.memory.forget(id)
  }
  private async transcribe(rid: string, path: string) {
    try {
      const text = await transcribeOnline(this.speech('asr'), this.speechKey('asr'), path, AbortSignal.timeout(45_000), this.speechFetch())
      await this.o.voice.request('transcribed', { rid, text })
    } catch (error) {
      this.o.report(error)
      await this.o.voice.request('transcribed', { rid, error: error instanceof Error ? error.message : '在线语音识别失败' }).catch(() => {})
    }
  }
  private rev = 0
  private emit() { this.o.changed(this.snapshot()) }
  /** The stage videos of the active character: 图零零's bundled catalog, or the user character's own videos. */
  private get stage(): Catalog {
    const c = this.o.character()
    if (!c) {
      // 聊天形象 follows the outfit (R027): her worn outfit's own idle videos, else the bundled ones.
      const own = this.o.builtinIdle?.() ?? []
      return own.length ? { ...this.catalog, idle: own.map(v => ({ id: 'idle-' + v.assetId, file: '', start: 0, end: v.durationMs / 1000, url: v.url })) } : this.catalog
    }
    return { idle: c.idle.map(v => ({ id: 'idle-' + v.assetId, file: '', start: 0, end: v.durationMs / 1000, url: v.url })), actions: c.actions.map(a => ({ id: 'act-' + a.assetId, file: '', start: 0, end: a.durationMs / 1000, url: a.url, label: a.label, describe: a.label })), keywords: [] }
  }
  private cueFor(kind: TulingCue['kind'], clipId?: string): TulingCue {
    const stage = this.stage
    const id = clipId ?? (kind === 'sleep' ? stage.sleep?.id : kind === 'wake' ? stage.wake?.id : stage.idle[0]?.id) ?? ''
    return { seq: ++this.seq, kind, clipId: id }
  }
  private cue(kind: TulingCue['kind'], clipId?: string) { this.value.cue = this.cueFor(kind, clipId) }
  private lastLook?: string
  /** The worn outfit or its chat look changed (R027): the page reloads the stage videos and starts from idle. */
  lookChanged() {
    const look = this.o.look?.() ?? ''
    if (this.lastLook === undefined) { this.lastLook = look; return }
    if (look === this.lastLook) return
    this.lastLook = look
    if (!this.turn && !this.speaking.size) this.cue('idle')
    this.emit()
  }

  clips(url: (file: string) => string): TulingClips {
    const c = (clip: Clip & { label?: string }) => ({ id: clip.id, url: clip.url ?? url(clip.file), start: clip.start, end: clip.end, label: clip.label, ...(clip.fade ? { fade: Math.min(2, Math.max(0, clip.fade)) } : {}) })
    const stage = this.stage, portrait = this.o.character()?.portrait
    const expressions = (this.o.character()?.expressions ?? []).flatMap(e => e.clip ? [{ id: 'mood-' + e.mood, url: e.clip.url, start: 0, end: e.clip.durationMs / 1000, label: e.mood }] : [])
    return { idle: stage.idle.map(c), sleep: stage.sleep && c(stage.sleep), wake: stage.wake && c(stage.wake), actions: this.actionList.map(a => a.url ? { id: a.id, url: a.url, start: 0, end: a.end, label: a.label, custom: true } : c(a)), keywords: stage.keywords.map(c), expressions, ...(portrait ? { portrait } : {}) }
  }
  /** Built-in actions plus the ones the user taught her; an action whose video was removed is skipped. */
  private get actionList(): Action[] {
    const custom = this.settings.customActions.flatMap(a => {
      const asset = this.o.asset(a.assetId)
      return asset?.kind === 'video' ? [{ id: a.id, file: '', start: 0, end: (asset.durationMs || 0) / 1000, label: a.label, describe: '用户教你的动作', url: asset.url, custom: true }] : []
    })
    // The actions taught in 设置 belong to 图零零; another character brings her own.
    return this.o.character() ? this.stage.actions : [...this.catalog.actions, ...custom]
  }
  clipFile(name: string) {
    const all = [...this.catalog.idle, this.catalog.sleep, this.catalog.wake, ...this.catalog.actions, ...this.catalog.keywords].filter(Boolean) as Clip[]
    if (!all.some(c => c.file === name)) throw Error('无效视频')
    return join(this.o.clipsRoot, name)
  }
  /** Save the taught actions; Pi starts again with the new action list on the next turn (the conversation stays). */
  private async saveActions(customActions: TulingSettings['customActions']) {
    this.settings = tulingSettingsSchema.parse({ ...this.settings, customActions })
    this.storePrefs()
    const file = join(this.o.root, 'settings.json')
    writeFileSync(file + '.partial', JSON.stringify(this.settings, null, 2)); renameSync(file + '.partial', file)
    if (this.agent) { const old = this.agent; this.agent = undefined; await old.close().catch(() => {}) }
    this.emit()
  }
  private hardwareInfo?: Promise<TulingHardware>
  private hardware() { return this.hardwareInfo ??= this.o.hardware().catch(() => ({ ramGb: 0 })) }
  /** R048 一键下载: created on first use; it downloads in the background and reports through the state (downloading). */
  private downloader?: LocalModelDownloads
  private get downloads() {
    return this.downloader ??= new LocalModelDownloads({ modelsDir: this.o.modelsDir, extract: (archive, into) => this.o.voice.request('extract', { archive, into }).then(() => {}),
      changed: state => { const phase = this.value.downloading?.phase; this.value.downloading = state; if (state.phase !== phase) void this.refreshLocalImage(); this.emit() }, installed: kinds => this.modelsChanged(kinds), report: error => this.o.report(error) })
  }
  /** R060: state.localImage for the image buttons — 正在下载 while 一键下载 fetches the image models, else the service's own answer. */
  private async refreshLocalImage() {
    if (!this.o.localImage) return
    const fetching = this.value.downloading?.phase === 'running' && this.value.downloading.rows.some(r => r.kind === 'image' && r.state !== 'done')
    const next = fetching ? { ready: false, note: '本地生图模型正在下载', canDownload: false } : await this.o.localImage.status().catch(() => ({ ready: false, note: '本地生图暂时不可用', canDownload: false }))
    if (JSON.stringify(next) === JSON.stringify(this.value.localImage)) return
    this.value.localImage = next; this.emit()
  }
  /** Which local models are in place (设置 → 模型, the first-run setup, 一键下载). */
  private async modelFiles() {
    let voice: Record<string, string | null> = { asr: '语音组件没有启动', vad: '语音组件没有启动', wake: '语音组件没有启动', voice: '语音组件没有启动' }
    try { voice = (await this.o.voice.request<{ models: Record<string, string | null> }>('status')).models } catch (error) { this.o.report(error) }
    const llm = this.o.small.missing()
    const tts = this.o.clone.missing()
    // R060: the image models count only where this PC can run them (enough GPU memory, the engine is bundled).
    const image = await this.o.localImage?.status().catch(() => undefined)
    void this.refreshLocalImage()   // files put in by hand show up on the buttons too
    return [{ id: 'llm' as const, ready: !llm, missing: llm }, ...(['asr', 'vad', 'wake'] as const).map(id => ({ id, ready: !voice[id], missing: voice[id] || undefined })), { id: 'tts' as const, ready: !tts, missing: tts }, { id: 'voice' as const, ready: !voice.voice, missing: voice.voice || undefined }, ...(image && (image.ready || image.canDownload) ? [{ id: 'image' as const, ready: image.ready, missing: image.ready ? undefined : image.note }] : [])]
  }
  /** New model files arrived (dragged in or downloaded): running parts keep the old files open, so restart what changed. */
  private async modelsChanged(kinds: Set<string>) {
    if (kinds.has('llm')) this.o.small.stop()
    if (kinds.has('tts')) { this.o.clone.stop(); this.o.clone.slow = false }
    if (['asr', 'vad', 'wake', 'voice'].some(k => kinds.has(k))) { const listening = this.value.listening; this.o.voice.stop(); this.value.listening = false; if (listening) await this.listen(true) }
    if (kinds.has('image')) await this.refreshLocalImage()
    this.emit()
    if (kinds.size && this.settings.preheat && this.settings.mode === 'local') void this.preheat()
  }
  /**
   * Load the local chat model and her voice in the background (shortly after start, after new models arrive), so
   * the first answer takes seconds instead of minutes. Off in settings → 不提前准备; skipped in online mode.
   */
  /**
   * R060 本地生图 needs the GPU memory the local chat / voice / memory models hold: stop them, keep 提前准备 from loading
   * them again, and let a local chat (and the orb) wait until the picture is drawn. Returns the release.
   */
  private imageHold = new Hold()
  holdForImage(): () => void {
    const release = this.imageHold.take()
    this.o.small.stop(); this.o.clone.stop(); this.embedder?.stop()
    return release
  }
  private async waitForImage() {
    if (!this.imageHold.held) return
    this.value.notice = '正在画图，画完马上回你'; this.emit()
    await this.imageHold.wait()
    this.value.notice = undefined; this.emit()
  }
  async preheat() {
    if (this.imageHold.held || !this.settings.preheat || this.settings.mode !== 'local' || this.o.small.missing() || this.o.small.running) return
    try { await this.warmVoice(); await this.o.small.ensure() } catch (error) { this.o.report(error) }
  }
  private unloadIdle() {
    if (this.turn || this.speaking.size || this.saying || this.value.listening) { this.lastUse = Date.now(); return }   // count from when she finished
    if (Date.now() - this.lastUse < IDLE_UNLOAD_MS || !this.o.small.running) return
    this.o.small.stop(); this.o.clone.stop(); this.embedder?.stop()
  }
  /** Pi's play_action tool lands here. */
  readonly actions = {
    list: () => this.actionList.map(a => ({ id: a.id, label: a.label, describe: a.describe })),
    play: (id: string) => { this.cue('action', id); this.emit() },
  }

  // ---------- Pi ----------
  /**
   * Who she is, shared with the orb: the active character's card, or for 图零零 the card chosen in 设置.
   * The chat adds its own rules (and the user card with time stamps); the orb adds its rules.
   */
  identity(options: { user?: boolean } = {}) {
    const s = this.settings, ch = this.o.character()
    const base = ch ? cardPrompt(ch.name, ch.card) : s.persona === 'custom' && s.customPersona.trim() ? s.customPersona.trim() : s.persona === 'tuling' || s.persona === 'custom' ? defaultPersona : personaPresets[s.persona]
    return base + (options.user ? userPrompt({ name: s.userName, profile: s.userProfile }, { timeStamps: false }) + this.remembered() : '')
  }
  private persona() {
    const s = this.settings
    const ch = this.o.character()
    const base = this.identity()
    const actions = this.actionList.map(a => `${a.id}（${a.label}）：${a.describe}`).join('；')
    const games = s.permission === 'chat' || s.mode === 'local'
      ? (s.mode === 'local'
        ? '\n你现在只陪用户聊天，不能操作这台电脑（本地模型带不动）。用户让你换壁纸、开游戏、处理文件之类时，告诉他到「设置 → 运行方式」改用自定义在线就可以。'
        : '\n你现在只陪用户聊天，不能操作这台电脑。用户让你换壁纸、开游戏、处理文件之类时，告诉他可以在聊天页顶部把「只聊天」改成「需要确认」或「全部权限」。')
      : '\n你可以用工具帮用户操作这台电脑：查看桌面和素材、换壁纸、打开游戏、读写文件、运行 PowerShell 命令。只在用户明确要你做时才动手，动手前用一句话说你要做什么。'
        + (s.permission === 'confirm' ? '会改动电脑的操作会自动请用户确认，你不用再口头追问；用户不同意就说你没有做。' : '')
        + '\n用户明确让你打开或启动某个游戏时，先用 games_list 查他配置的游戏名单，再用 game_launch 启动；名单里没有就告诉他到「设置 → 悬浮球」里添加。'
    const moods = (ch?.expressions ?? []).filter(e => e.clip || e.voicePath).map(e => e.mood)
    return base + userPrompt({ name: s.userName, profile: s.userProfile }) + this.remembered() + expressionPrompt(moods) + '\n' + rules + games + (actions ? '\n想用肢体表达时调用 play_action，同时照常说话；用户只是聊天时不必调用。可用动作：' + actions + '。' : '')
  }
  private get engine() { return this.agent ??= this.o.agent(this.persona()) }
  async initialize() {
    this.loadedWho = this.who
    if (!this.sessionId) return
    const engine = this.engine, sessionId = this.sessionId
    try { const view = await engine.command({ type: 'assistant.open', sessionId }) as { messages: { id: string; role: 'user' | 'assistant'; text: string; timestamp: number }[] }; if (sessionId !== this.sessionId) return; this.adopt(view.messages); this.emit() }
    catch (error) {
      // Replaced meanwhile (another character, changed settings): the newer one loads the conversation. Do not drop
      // the session id then; forgetting it would start a new conversation and hide the old messages.
      if (sessionId !== this.sessionId) return
      if (engine !== this.agent) return void this.initialize()   // same conversation, newer host: load it there
      this.o.report(error); this.sessionId = undefined; return
    }
    // A conversation that ended while TooDesktop was closed (or before the switch) still gets its diary entry.
    const last = this.messages.at(-1)?.at ?? 0
    if (last && Date.now() - last >= DIARY_QUIET) { const who = this.who; void this.writeDiary(who, this.diaryLines(who)).then(() => this.tidyUp(who)) }
    else if (last) this.scheduleDiary()
  }
  // ---------- diary (R040 phase two) ----------
  /** The messages of the current conversation not yet in a diary entry (chat page and orb). */
  private diaryLines(who: string) {
    const from = this.memory.diaryUpTo(who)
    return [...this.messages, ...this.local, ...this.orbLines].filter(m => m.text.trim() && m.at > from).sort((a, b) => a.at - b.at)
  }
  /** A diary entry once the conversation has been quiet for a while (each new reply starts the wait again). */
  private scheduleDiary() {
    clearTimeout(this.diaryTimer)
    this.diaryTimer = setTimeout(() => { const who = this.who; if (!this.turn) void this.writeDiary(who, this.diaryLines(who)).then(() => this.tidyUp(who)); else this.scheduleDiary() }, DIARY_QUIET); this.diaryTimer.unref?.()
  }
  /**
   * Once a day, after a conversation has gone quiet: merge repeats, settle contradictions and rewrite TA 眼中的你
   * (phase three). Changes stay out of the chat's “TA 记住了” lines; a failed call tries again next time.
   */
  private async tidyUp(who: string) {
    const today = dayOf()
    if (this.tidying || this.turn || !this.memory.needsTidy(who, today)) return
    this.tidying = true
    try {
      const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
      const known = this.memory.list(who).filter(m => m.kind !== 'diary').sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).slice(0, 120).map((memory, i) => ({ ref: 'm' + (i + 1), memory }))
      const result = await this.o.router.chat({ maxTokens: Math.min(1500, profile.maxTokens), tools: [], messages: [
        { role: 'system', content: tidyPrompt(today, known, this.memory.relationship(who)) },
        { role: 'user', content: '请整理。' },
      ] }, profile, AbortSignal.timeout(180_000), () => {}, () => {})
      const t = parseTidy(result.text)
      if (this.memory.tidy(who, t.ops, new Map(known.map(k => [k.ref, k.memory.id])), t.relationship, today) && who === this.who) this.memoryChanged(false)
    } catch (error) { this.o.report(error) } finally { this.tidying = false }
  }
  // ---------- recall by meaning and old conversations (phase three) ----------
  private get embed() { const p = this.o.small.paths; return p ? this.embedder ??= new EmbeddingModel({ server: p.server, models: p.models, log: join(p.logDir, 'embed.log'), bundled: this.o.voice.bundledModels }) : undefined }
  /**
   * How close each experience / diary entry is to the message (cosine), or undefined without the model. Vectors are
   * cached per memory text; a slow first start does not hold up the reply (it finishes in the background).
   */
  private async similarities(who: string, text: string) {
    const e = this.embed
    if (!e?.available) return undefined
    const work = (async () => {
      const model = basename(e.file()!), items = this.memory.list(who).filter(m => m.kind === 'event' || m.kind === 'diary')
      const cache = this.memory.vectors(who, model), hash = (t: string) => createHash('sha1').update(t).digest('hex').slice(0, 12)
      const missing = items.filter(m => cache[m.id]?.t !== hash(m.text)).slice(0, 200)
      if (missing.length) {
        const vectors = await e.embed(missing.map(m => m.text))
        missing.forEach((m, i) => { cache[m.id] = { t: hash(m.text), v: vectors[i] } })
        const live = new Set(items.map(m => m.id)); for (const id of Object.keys(cache)) if (!live.has(id)) delete cache[id]
        this.memory.saveVectors(who, model, cache)
      }
      const [q] = await e.embed([EMBED_QUERY + text])
      return new Map(items.filter(m => cache[m.id]).map(m => [m.id, cosine(q, cache[m.id].v)]))
    })()
    work.catch(error => this.o.report(error))
    return Promise.race([work.catch(() => undefined), new Promise<undefined>(r => { setTimeout(r, 4000) })])
  }
  /** Every line of the current conversation from Pi's session file (older parts are no longer in her context). */
  private pastLines() {
    if (!this.sessionId) return []
    const dir = join(this.o.root, 'agent', 'sessions', this.sessionId), out: { role: 'user' | 'assistant'; text: string; at: number }[] = []
    let files: string[] = []
    try { files = readdirSync(dir).filter(f => f.endsWith('.jsonl')).sort() } catch { return [] }
    for (const f of files) for (const line of readFileSync(join(dir, f), 'utf8').split('\n')) {
      if (!line.trim()) continue
      try {
        const e = JSON.parse(line), m = e?.message
        if (e?.type !== 'message' || (m?.role !== 'user' && m?.role !== 'assistant')) continue
        const raw = typeof m.content === 'string' ? m.content : Array.isArray(m.content) ? m.content.filter((p: { type?: string }) => p?.type === 'text').map((p: { text?: string }) => p.text ?? '').join('') : ''
        const text = m.role === 'user' ? withoutTimeStamp(raw) : withoutExpressionTags(raw)
        const at = typeof m.timestamp === 'number' ? m.timestamp : Date.parse(e.timestamp)
        if (text.trim() && Number.isFinite(at)) out.push({ role: m.role, text: text.trim(), at })
      } catch { /* a broken line */ }
    }
    return out.sort((a, b) => a.at - b.at)
  }
  /**
   * One entry about these lines for `who` (captured before a switch, so they stay hers). Fewer than two things the
   * user said are not a conversation; the model may also decide there is nothing worth writing.
   */
  private async writeDiary(who: string, lines: { role: 'user' | 'assistant'; text: string; at: number }[]) {
    if (this.writingDiary || lines.filter(l => l.role === 'user').length < 2 || !this.memory.options(who).enabled) return
    this.writingDiary = true
    try {
      const { modelId } = await this.sharedModel(), profile = this.o.router.resolve(modelId)
      const talk = lines.slice(-60).map(m => `${m.role === 'user' ? '用户' : '角色'}：${m.text.slice(0, 200)}`).join('\n')
      const result = await this.o.router.chat({ maxTokens: Math.min(300, profile.maxTokens), tools: [], messages: [
        { role: 'system', content: diaryPrompt(`${dayOf(new Date(lines.at(-1)!.at))}`) },
        { role: 'user', content: talk },
      ] }, profile, AbortSignal.timeout(120_000), () => {}, () => {})
      this.memory.addDiary(who, parseDiary(result.text), lines.at(-1)!.at)
      if (who === this.who) this.memoryChanged(false)
    } catch (error) { this.o.report(error) } finally { this.writingDiary = false }
  }
  private async session() {
    if (this.sessionId) return this.sessionId
    const session = await this.engine.command({ type: 'assistant.create' }) as AssistantSession
    this.sessionId = session.id
    writeFileSync(this.sessionFile(), JSON.stringify({ id: session.id }))
    await this.engine.command({ type: 'assistant.rename', sessionId: session.id, title: `和${this.o.character()?.name ?? '图零零'}聊天` })
    return session.id
  }
  private adopt(messages: { id: string; role: 'user' | 'assistant'; text: string; timestamp: number }[]) {
    this.messages = messages.filter(m => m.text.trim()).map(m => ({ id: m.id, role: m.role, text: m.role === 'user' ? withoutTimeStamp(m.text) : withoutExpressionTags(m.text), at: m.timestamp }))
  }
  /** The orb's chat answers with the same model as this chat (设置 → 运行方式); local gets the server ready first. */
  async sharedModel(): Promise<{ modelId: string; local: boolean }> {
    this.lastUse = Date.now()
    if (this.settings.mode !== 'local') return { modelId: this.modelId(), local: false }
    const missing = this.o.small.missing()
    if (missing) throw Error(/重新安装/.test(missing) ? missing : '还没有放好本地对话模型，可以在设置 → 运行方式里改用自定义在线。')
    await this.waitForImage()
    await this.o.small.ensure(); this.lastUse = Date.now()
    return { modelId: this.modelId(), local: true }
  }
  /** 图零零's bundled stage videos (the character list shows the count). */
  builtinClipCount() { return this.catalog.idle.length + this.catalog.actions.length + this.catalog.keywords.length }
  /** The active character changed or was edited: her own conversation, persona, wake word and stage. */
  async characterChanged() {
    // Switching away: the conversation so far goes into the previous character's diary (an edit keeps the same one).
    const previous = this.loadedWho
    if (previous && previous !== this.who) { const lines = this.diaryLines(previous); clearTimeout(this.diaryTimer); void this.writeDiary(previous, lines) }
    await this.interrupt().catch(() => {})
    if (this.agent) { const old = this.agent; this.agent = undefined; void old.close().catch(() => {}) }
    this.sessionId = undefined; this.messages = []; this.local = []; this.pendingUser = undefined
    this.recalled = []; this.carry = undefined; this.extractDue = false; this.explicitDue = false; this.orbLines = []; this.lastRemoved = undefined; clearTimeout(this.lookBackTimer); this.personaStale = false
    try { const id = JSON.parse(readFileSync(this.sessionFile(), 'utf8')).id; if (typeof id === 'string' && /^[a-f0-9-]{36}$/.test(id)) this.sessionId = id } catch { /* her first conversation */ }
    // Her own settings (wake words, how much she may do, greetings…); the first time, she starts from the current ones.
    const next = this.characterSettings(false)
    if (JSON.stringify(next) !== JSON.stringify(this.settings)) await this.command({ type: 'configure', settings: next }, f => f)
    this.cue('idle'); this.emit()
    await this.initialize()
    this.emit()
  }
  /**
   * The effective settings for the active character: the shared ones, 图零零's own keys and hers. A character
   * without a record yet gets one from the current settings (startup = the settings are already hers; switching =
   * her own wake words), so moving to per-character settings changes nothing she does.
   */
  private characterSettings(startup: boolean): TulingSettings {
    const store = this.o.prefs, ch = this.o.character()
    if (!store) {
      if (startup) return this.settings
      return { ...this.settings, wakeWords: wakeWordsFor(ch?.name, this.settings.wakeWords) }
    }
    let builtin = store.get(BUILTIN_PREFS_ID)
    if (!builtin || builtinPrefKeys.some(k => builtin![k] === undefined)) { builtin = { ...pickPrefs(this.settings, builtinPrefKeys), ...builtin }; store.set(BUILTIN_PREFS_ID, builtin) }
    let own = ch ? store.get(ch.id) : builtin
    // Values saved for her before she was ever active (character settings page) win over the starting ones.
    if (!hasCharacterPrefs(own)) own = { ...own, ...seedPrefs(this.settings, ch?.name, startup), ...pickPrefs(own ?? {}, characterPrefKeys) }
    // Switching to her (or editing her) gives her the wake words of her current name, unless the user chose them.
    else if (!startup && !own!.wakeCustom) own = { ...own, wakeWords: wakeWordsFor(ch?.name, own!.wakeWords!) }
    if (JSON.stringify(own) !== JSON.stringify(ch ? store.get(ch.id) : builtin)) {
      store.set(this.who, ch ? own! : { ...builtin, ...own })
      if (!ch) builtin = { ...builtin, ...own }
    }
    return tulingSettingsSchema.parse(applyPrefs(this.settings, builtin, own))
  }
  /** Settings were changed: the per-character ones go to the active character, 图零零's own ones to her. */
  private storePrefs() {
    const store = this.o.prefs
    if (!store) return
    const own = pickPrefs(this.settings, characterPrefKeys), builtin = pickPrefs(this.settings, builtinPrefKeys)
    if (this.who === BUILTIN_PREFS_ID) store.set(BUILTIN_PREFS_ID, { ...store.get(BUILTIN_PREFS_ID), ...own, ...builtin })
    else { store.set(this.who, { ...store.get(this.who), ...own }); store.set(BUILTIN_PREFS_ID, { ...store.get(BUILTIN_PREFS_ID), ...builtin }) }
  }
  /** The one chat model the whole app uses, for callers outside this chat (AI 创作). */
  chatModelId() { return this.modelId() }
  /** The model Pi uses: the bundled local server (registered once as a local connection) or the user's online one. */
  private modelId() {
    if (this.settings.mode === 'online') return this.settings.modelId
    // The bundled server normally listens on 11461; when another program holds that port it moves, and so does the profile.
    const baseUrl = `http://127.0.0.1:${this.o.small.port}/v1`
    const existing = this.o.router.list().find(m => m.location === 'local' && /^http:\/\/127\.0\.0\.1:11[45]\d\d\/v1$/.test(m.baseUrl) && m.name === localName)
      ?? this.o.router.list().find(m => m.location === 'local' && m.baseUrl.includes(':11461'))
    const profile = { name: localName, protocol: 'openai-compatible' as const, location: 'local' as const, baseUrl, model: 'local', vision: false, tools: true, contextWindow: 16384, maxTokens: 2048 }
    if (existing?.id && existing.baseUrl === baseUrl && existing.contextWindow === profile.contextWindow) return existing.id
    return this.o.router.save({ ...(existing?.id ? { id: existing.id, revision: existing.revision } : {}), ...profile }).id!
  }

  /** Pi progress: stream the current reply into sentences, finish or fail the turn. */
  update(update: AssistantUpdate) {
    if (!this.sessionId) return
    if (update.view?.sessionId === this.sessionId) this.adopt(update.view.messages)
    const turn = this.turn
    if (turn) {
      const task = update.overview.tasks.filter(t => t.sessionId === this.sessionId && !turn.known.has(t.id)).at(-1)
      if (task) turn.taskId = task.id
      const view = update.view?.sessionId === this.sessionId ? update.view : undefined
      const current = turn.taskId && view ? view.messages.filter(m => m.role === 'assistant' && m.taskId === turn.taskId) : []
      if (current.length) turn.replyIds = new Set(current.map(m => m.id))
      const reply = current.map(m => m.text).join('')
      if (reply.length > turn.spoken) { this.value.notice = undefined; const delta = reply.slice(turn.spoken); turn.spoken = reply.length; turn.pending += delta; this.value.partial = withoutPartialTag(reply); clearTimeout(turn.timer); this.flush(false) }
      if (task && ['completed', 'failed', 'cancelled', 'interrupted'].includes(task.phase)) {
        clearTimeout(turn.timer)
        // The conversation outgrew the model's context (long talks, big tool results): carry on in a fresh one, once.
        if (task.phase === 'failed' && /上下文/.test(task.error || '') && !turn.fresh) {
          clearTimeout(turn.timer); this.turn = undefined; this.value.partial = ''
          this.carry = this.messages.filter(m => m.text.trim()).slice(-8).map(m => `${m.role === 'user' ? '用户' : '你'}：${m.text.slice(0, 80)}`).join('；').slice(0, 1200)
          this.local = [...this.messages.filter(m => m.text.trim()), ...this.local]; this.messages = []
          this.sessionId = undefined; writeFileSync(this.sessionFile(), '{}')
          this.value.notice = '聊得太久啦，我换一页新的继续～'; this.emit()
          void this.send(turn.text, true); return
        }
        if (task.phase === 'failed') { this.value.error = this.friendly(task.error); this.o.report(Error(task.error || 'tuling task failed')) }
        this.flush(true); this.turn = undefined; this.value.partial = ''; this.replyDone = true; this.value.notice = undefined
        if (this.personaStale) this.refreshPersona()
        if (task.phase === 'completed' && this.extractDue) this.scheduleLookBack()
        if (task.phase === 'completed') this.scheduleDiary()
        if (task.phase === 'completed' && this.settings.mode === 'local') this.o.small.saveCache()
        if (!this.speaking.size && !this.saying) this.value.phase = this.value.listening ? 'awake' : 'off'
      } else if (task && this.value.phase !== 'speaking') this.value.phase = 'thinking'
    }
    this.emit()
  }

  // ---------- commands ----------
  async command(command: TulingCommand, clipUrl: (file: string) => string): Promise<TulingReply> {
    if (command.type === 'clips' || command.type === 'send' || command.type === 'listen' || command.type === 'configure') this.lastUse = Date.now()
    switch (command.type) {
      case 'state': break
      case 'confirm': if (this.pendingConfirm?.id === command.id) this.pendingConfirm.answer(command.allow); break
      case 'clips': void this.preheat(); return { ok: true, state: this.snapshot(), clips: this.clips(clipUrl) }
      case 'models': return { ok: true, state: this.snapshot(), models: this.onlineModels(), local: { ready: !this.o.small.missing(), missing: this.o.small.missing() } }
      case 'send': void this.send(command.text); break
      case 'listen': await this.listen(command.on); break
      case 'played': this.played(command.id); break
      case 'stop': await this.interrupt(); this.cue('idle'); break
      case 'clear': {
        await this.interrupt()
        if (this.sessionId) await this.engine.clearHistory(this.sessionId).catch(error => this.o.report(error))
        this.sessionId = undefined; this.messages = []; this.local = []; this.pendingUser = undefined; writeFileSync(this.sessionFile(), '{}'); this.cue('idle')
        // A cleared conversation gets no diary entry (what was already remembered stays).
        clearTimeout(this.diaryTimer); this.memory.addDiary(this.who, undefined, Date.now()); break
      }
      case 'configure': {
        const personaChanged = command.settings.persona !== this.settings.persona || command.settings.customPersona !== this.settings.customPersona || command.settings.permission !== this.settings.permission || command.settings.mode !== this.settings.mode
        const preheatOff = this.settings.preheat && !command.settings.preheat, preheatOn = !this.settings.preheat && command.settings.preheat
        this.settings = tulingSettingsSchema.parse(command.settings)
        this.storePrefs()
        const file = join(this.o.root, 'settings.json')
        writeFileSync(file + '.partial', JSON.stringify(this.settings, null, 2)); renameSync(file + '.partial', file)
        if (personaChanged && this.agent) { const old = this.agent; this.agent = undefined; void old.close().catch(() => {}) }   // the next turn starts Pi with the new persona; the conversation stays
        if (this.value.listening) await this.listen(true)
        // 提前准备 off frees the GPU right away (unless she is answering); on starts loading now.
        if (preheatOff && !this.turn && !this.speaking.size) { this.o.small.stop(); this.o.clone.stop() }
        if (preheatOn) void this.preheat()
        break
      }
      case 'online-save': {
        const old = command.id ? this.o.router.list().find(m => m.id === command.id) : undefined
        const saved = this.o.router.save({ ...(old ? { id: old.id, revision: old.revision } : {}), name: command.name, protocol: 'openai-compatible', location: 'remote', baseUrl: command.baseUrl, model: command.model, vision: false, tools: true, contextWindow: 65536, maxTokens: 4096 }, command.apiKey)
        await this.command({ type: 'configure', settings: { ...this.settings, mode: 'online', modelId: saved.id! } }, clipUrl)
        return { ok: true, state: this.snapshot(), models: this.onlineModels() }
      }
      case 'model-status': {
        const files = await this.modelFiles()
        const chatModel = this.o.small.modelFile()?.split(/[\\/]/).pop()
        return { ok: true, state: this.snapshot(), files, modelsDir: this.o.modelsDir, hardware: await this.hardware(), chatModel }
      }
      case 'model-import': {
        if (this.value.importing) throw new AppError('tuling_import', '正在放入模型，请等这一批完成')
        const paths = command.paths?.length ? command.paths : await this.o.pickModelFiles()
        if (!paths.length) return { ok: true, state: this.snapshot() }
        const imported: ImportResult & { generation?: boolean } = { imported: [], skipped: [] }
        const progress = (p: { name: string; stage: string; progress: number }) => { this.value.importing = p; this.emit() }
        try {
          // TooDesktop model packs carry every model at once (and H3 for video generation); anything else is a single model file.
          const packs: string[] = [], files: string[] = []
          for (const path of paths) (await isModelPack(path) ? packs : files).push(path)
          for (const pack of packs) {
            try {
              const r = await importModelPack(pack, { modelsDir: this.o.modelsDir, generationRoot: this.o.generationRoot }, progress)
              imported.imported.push(...r.kinds.map(kind => ({ name: basename(pack), kind })))
              if (r.generation) imported.generation = true
            } catch (error) { imported.skipped.push({ name: basename(pack), reason: error instanceof Error && /[一-鿿]/.test(error.message) ? error.message : '模型包读不了：文件可能没下载完整，请重新下载后再试' }) }
          }
          if (files.length) { const r = await importModels(files, this.o.modelsDir, progress, (archive, into) => this.o.voice.request('extract', { archive, into })); imported.imported.push(...r.imported); imported.skipped.push(...r.skipped) }
        } finally { this.value.importing = undefined }
        if (imported.generation) await this.o.generationImported().catch(error => this.o.report(error))
        await this.modelsChanged(new Set(imported.imported.map(i => i.kind)))
        return { ok: true, state: this.snapshot(), imported }
      }
      case 'model-download': {
        if (command.action === 'pause') { this.downloader?.pause(); return { ok: true, state: this.snapshot() } }
        const ready = Object.fromEntries((await this.modelFiles()).map(f => [f.id, f.ready]))
        const hardware: TulingHardware = await this.hardware()
        const items = recommendedDownloads(hardware.vramGb ?? 0, ready)
        const plan = await planDownloads(this.o.modelsDir, items)
        if (command.action === 'start' && !this.downloads.running) {
          if (this.value.importing) throw new AppError('tuling_import', '正在放入模型，请等这一批完成')
          const gb = (n: number) => (n / 1024 ** 3).toFixed(1) + ' GB'
          if (!plan.enough) throw new AppError('tuling_download', `磁盘空间不够：还要 ${gb(plan.needBytes)}，${plan.folder} 只剩 ${gb(plan.freeBytes)}。清出空间后再点「开始下载」`)
          this.downloads.start(items)
        }
        return { ok: true, state: this.snapshot(), download: plan }
      }
      case 'model-pack-probe': { const packs: string[] = []; for (const p of command.paths) if (await isModelPack(p)) packs.push(p); return { ok: true, state: this.snapshot(), packs } }
      case 'open-models': mkdirSync(this.o.modelsDir, { recursive: true }); await this.o.openFolder(this.o.modelsDir); break
      case 'action-add': {
        const asset = this.o.asset(command.assetId)
        if (asset?.kind !== 'video') throw new AppError('tuling_action', '只能用视频教 TA 动作')
        if (this.actionList.some(a => a.label === command.label)) throw new AppError('tuling_action', `已经有叫“${command.label}”的动作了，换个名字吧`)
        if (this.settings.customActions.length >= 24) throw new AppError('tuling_action', '最多教 TA 24 个动作，可以先删掉不用的')
        await this.saveActions([...this.settings.customActions, { id: randomUUID(), assetId: command.assetId, label: command.label }])
        return { ok: true, state: this.snapshot(), clips: this.clips(clipUrl) }
      }
      case 'action-remove':
        await this.saveActions(this.settings.customActions.filter(a => a.id !== command.id))
        return { ok: true, state: this.snapshot(), clips: this.clips(clipUrl) }
      case 'voice-key': this.saveVoiceKey(command.which, command.key); break
      case 'greet': void this.greet(); break
      case 'memory-list': return { ok: true, state: this.snapshot(), memories: this.memory.list(this.who).map(memoryView).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)), relationship: forUser(this.memory.relationship(this.who)) }
      case 'memory-relationship': this.memory.setRelationship(this.who, fromUser(command.text)); this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-edit': if (this.memory.edit(this.who, command.id, command.text)) this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-remove': { const removed = this.memory.remove(this.who, command.id); if (removed) { this.lastRemoved = { who: this.who, memory: removed }; this.memoryChanged() } return { ok: true, state: this.snapshot() } }
      case 'memory-restore': { const last = this.lastRemoved; if (last?.who === this.who && last.memory.id === command.id) { this.memory.restore(this.who, last.memory); this.lastRemoved = undefined; this.memoryChanged() } return { ok: true, state: this.snapshot() } }
      case 'memory-clear': this.memory.clear(this.who); this.lastRemoved = undefined; this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-add': this.memory.add(this.who, command.text); this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-pin': if (this.memory.pin(this.who, command.id, command.pinned)) this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-undo': if (this.memory.undo(this.who, command.note)) this.memoryChanged(); return { ok: true, state: this.snapshot() }
      case 'memory-options': {
        const { type: _type, ...change } = command
        this.memory.configure(this.who, change)
        // The switch changes what her prompt carries; the chat notes and the explanation do not.
        this.memoryChanged(change.enabled !== undefined); return { ok: true, state: this.snapshot() }
      }
      case 'microphones': return { ok: true, state: this.snapshot(), microphones: (await this.o.voice.request<{ microphones: string[] }>('devices')).microphones }
      case 'persona-draft': return { ok: true, state: this.snapshot(), draft: await this.draftPersona(command.idea) }
      case 'prompt-draft': return { ok: true, state: this.snapshot(), draft: await this.draftPrompt(command.kind, command.need, command.current) }
      case 'voice-test': {
        if (command.which === 'tts') { const id = await this.synthesize(`你好，我是${this.o.character()?.name || '图零零'}。以后就用这个声音跟你说话啦。`); return { ok: true, state: this.snapshot(), speechUrl: `too-tuling://speech/${id}.wav` } }
        const text = await transcribeOnline(this.speech('asr'), this.speechKey('asr'), this.o.sampleRecording, AbortSignal.timeout(45_000), this.speechFetch())
        return { ok: true, state: this.snapshot(), detail: text || '（服务没有识别出文字）' }
      }
      case 'online-test': return { ok: true, state: this.snapshot(), detail: (await this.o.router.test(command.id)).detail }
      case 'online-remove': {
        this.o.router.remove(command.id)
        if (this.settings.modelId === command.id) await this.command({ type: 'configure', settings: { ...this.settings, mode: 'local' } }, clipUrl)
        return { ok: true, state: this.snapshot(), models: this.onlineModels() }
      }
    }
    this.emit()
    return { ok: true, state: this.snapshot() }
  }
  private onlineModels() { return this.o.router.list().filter(m => m.location === 'remote' && m.protocol !== 'managed').map(m => ({ id: m.id!, name: m.name, baseUrl: m.baseUrl, model: m.model, hasKey: !!(m as { hasKey?: boolean }).hasKey })) }

  // ---------- listen ----------
  voiceEvent(event: VoiceEvent) {
    if (event.event === 'wake') { void this.interrupt(); this.cue('wake'); this.value.phase = 'awake' }
    else if (event.event === 'utterance') { void this.send(event.text); return }
    else if (event.event === 'transcribe') { void this.transcribe(event.rid, event.path); return }
    else if (event.event === 'error') this.value.error = event.message
    else if (event.event === 'state') {
      if (event.state === 'off') { this.value.listening = false; if (this.value.phase !== 'speaking' && this.value.phase !== 'thinking') this.value.phase = 'off' }
      else if (this.value.phase !== 'speaking' && this.value.phase !== 'thinking') {
        const wasSleeping = this.value.phase === 'sleeping'
        this.value.phase = event.state === 'thinking' ? 'thinking' : event.state
        if (event.state === 'sleeping' && !wasSleeping) this.cue('sleep')
        else if (wasSleeping && event.state !== 'sleeping' && this.value.cue.kind === 'sleep') this.cue('idle')
      }
    }
    this.emit()
  }
  private async listen(on: boolean) {
    this.value.error = undefined
    if (!on) { await this.o.voice.request('stop-listening').catch(() => {}); this.value.listening = false; this.value.phase = 'off'; return }
    try {
      // Ask now (models may have been added since the engine started); only the four speech parts count — the status
      // also carries `root`, the models folder, which is not a missing model. MeloTTS (voice) is only the fallback
      // when 图零零's own voice model is there.
      const status = (await this.o.voice.request<{ models: Record<string, string | null> }>('status')).models
      // Online recognition / voice replace the local recognizer / voice; the wake word and the speech detector stay local.
      const online = { asr: this.speech('asr').mode === 'online', voice: this.speech('tts').mode === 'online' }
      const missing = (['asr', 'vad', 'wake', 'voice'] as const).filter(id => typeof status[id] === 'string' && !(id === 'voice' && this.o.clone.ready) && !(id === 'asr' && online.asr) && !(id === 'voice' && online.voice) && !(id === 'wake' && !this.settings.useWake)).map(id => status[id] as string)
      this.warmVoice()
      this.value.engine = { ready: missing.length === 0, missing }
      if (missing.length) throw Error('语音模型还没有放好，请在“设置 → 模型”里按说明放入模型文件')
      await this.o.voice.request('listen', { wake: this.settings.useWake, wakeWords: this.settings.wakeWords, remote: online.asr, microphone: this.settings.microphone })
      this.value.listening = true
      this.value.phase = this.settings.useWake ? 'sleeping' : 'awake'
    } catch (error) { this.value.listening = false; if (this.value.phase === 'sleeping' || this.value.phase === 'awake' || this.value.phase === 'hearing') this.value.phase = 'off'; this.value.error = error instanceof Error ? error.message : '麦克风没有打开'; this.o.report(error) }
  }

  // ---------- think ----------
  /** Stop the current reply (a new wake word / message / the stop button). */
  private async interrupt() {
    this.generation++; this.value.notice = undefined
    this.pendingConfirm?.answer(false)
    const turn = this.turn; this.turn = undefined; clearTimeout(turn?.timer)
    this.value.partial = ''; this.value.speech = []; this.speaking.clear(); this.replyDone = true
    if (this.value.phase === 'speaking' || this.value.phase === 'thinking') this.value.phase = this.value.listening ? 'awake' : 'off'
    void this.o.voice.request('pause', { on: false }).catch(() => {})
    const running = turn?.taskId && this.engine.overview().tasks.find(t => t.id === turn.taskId && !['completed', 'failed', 'cancelled', 'interrupted'].includes(t.phase))
    if (running) await this.engine.command({ type: 'assistant.cancel', taskId: running.id }).catch(() => {})
  }

  private async send(text: string, fresh = false) {
    clearTimeout(this.lookBackTimer)
    await this.interrupt()
    const generation = this.generation
    this.value.error = undefined; this.replyDone = false
    // Show what the user said right away; Pi's copy replaces it once Pi has it (the local model may still be loading).
    this.pendingUser = { id: randomUUID(), role: 'user', text, at: Date.now() }; this.emit()
    // Prepared videos win, as in G1: a keyword clip plays with its own line, a bare action name plays that action.
    const keyword = this.stage.keywords.find(k => k.keywords.some(w => text.includes(w)))
    const direct = !keyword && this.actionList.find(a => text.replace(/[，。！？,.!?\s]|图零零|请|你|来|做|个|一下|吧|呀/g, '') === a.label)
    if (keyword || direct) {
      const line = keyword ? keyword.reply : '好呀，' + (direct as { label: string }).label + '！'
      this.local.push({ id: randomUUID(), role: 'user', text, at: Date.now() }, { id: randomUUID(), role: 'assistant', text: line, at: Date.now() + 1 })
      keyword ? this.cue('keyword', keyword.id) : this.cue('action', (direct as { id: string }).id)
      this.value.phase = 'thinking'; this.emit()
      await this.say(line, generation); this.replyDone = true
      if (!this.speaking.size) this.value.phase = this.value.listening ? 'awake' : 'off'
      this.emit(); return
    }
    this.value.phase = 'thinking'; this.emit()
    try {
      // The voice server goes first so the chat model's --fit sees the GPU memory it already uses.
      if (this.settings.mode === 'local') { const missing = this.o.small.missing(); if (missing) throw Error(/重新安装/.test(missing) ? missing : '还没有放好对话模型：点“下载模型”，一键下载装好就能聊天；也可以改用自定义在线。')
        await this.waitForImage()
        const cold = !this.o.small.running
        if (cold) { this.value.notice = '正在打开本地模型，第一次要等一会儿（通常 1 分钟左右）…'; this.emit() }
        await this.warmVoice(); await this.o.small.ensure()
        if (cold) { this.value.notice = '本地模型已打开，第一句话会多想一会儿…'; this.emit() }
      }
      else void this.warmVoice()
      if (generation !== this.generation) return
      const sessionId = await this.session()
      const known = new Set(this.engine.overview().tasks.map(t => t.id))
      const turn = this.turn = { id: randomUUID(), known, spoken: 0, pending: '', text, fresh } as NonNullable<TulingChat['turn']>
      // Nothing streamed for a long time: give up with a clear message. The local model's first answer after loading
      // reads the whole system prompt and can take minutes on a busy or smaller GPU; an online service gets 90 s.
      const local = this.settings.mode === 'local', limit = local ? 240 : 90
      turn.timer = setTimeout(() => { if (this.turn === turn && !turn.spoken) { this.value.error = local ? `本地模型 ${limit / 60} 分钟没有回应：电脑可能太忙或显存不够，可以关掉其他大程序后再试，或在设置里改用在线模型。` : '在线模型 90 秒没有回应：请检查网络，或在设置里测试连接。'; void this.interrupt().then(() => this.emit()) } }, limit * 1000)
      const remembering = this.memory.options(this.who).enabled
      const similar = remembering && worthRecalling(text) ? await this.similarities(this.who, text) : undefined
      const related = remembering ? relatedEvents(this.memory.list(this.who), text, new Set(this.recalled.flat()), 3, Date.now(), similar) : []
      const past = remembering && asksAboutPast(text) ? searchPast(this.pastLines(), text) : []
      this.recalled = [...this.recalled, related.map(m => m.id)].slice(-3); this.memory.used(this.who, related.map(m => m.id))
      const carry = fresh && this.carry ? `[上一段对话：${markText(this.carry)}] ` : ''
      if (fresh) this.carry = undefined
      if (remembering && (this.memory.counted(this.who) || explicitMemory.test(text))) { this.extractDue = true; if (explicitMemory.test(text)) this.explicitDue = true }
      await this.engine.command({ type: 'assistant.submit', sessionId, requestId: turn.id, text: timeStamp() + carry + recallMark(related, past) + text, tools: this.tools(), desktopReference: false, modelId: this.modelId() })
    } catch (error) {
      if (generation !== this.generation) return
      this.o.report(error); this.value.notice = undefined
      this.value.error = this.friendly(error instanceof Error ? error.message : undefined)
      this.turn = undefined; this.replyDone = true; this.value.phase = this.value.listening ? 'awake' : 'off'; this.emit()
    }
  }

  /** Turn whatever went wrong (often raw English from a model service) into one plain sentence with a next step. */
  private friendly(raw?: string) {
    const text = raw ?? '', online = this.settings.mode !== 'local'
    if (/[一-鿿]/.test(text) && !/[a-z]{12,}/i.test(text)) return text   // already written for people
    if (/\b(401|403)\b|unauthori[sz]ed|invalid.{0,12}(api.?key|token)|incorrect api key|authentication/i.test(text)) return '在线模型的 Key 不对或已失效，请在“设置 → 运行方式”里重新填写。'
    if (/\b429\b|rate.?limit|quota|insufficient|balance|billing|余额/i.test(text)) return '在线模型额度用完了或请求太频繁，请稍后再试，或检查账户余额。'
    if (/context|too long|maximum.{0,20}tokens|exceeds/i.test(text)) return '聊天记录太长了，点右上角的垃圾桶清空后再聊。'
    if (/out of memory|\boom\b|DeviceMemory/i.test(text)) return '显卡内存不够了，请关掉其他占用显卡的程序后再试。'
    if (/\b404\b|model.{0,20}(not|does not) exist|unknown model|no such model/i.test(text)) return '在线服务找不到这个模型名，请在“设置 → 运行方式”里检查模型名称。'
    if (/fetch failed|ECONN|ENOTFOUND|ETIMEDOUT|EAI_AGAIN|network|socket|timeout|timed out|\b5\d\d\b/i.test(text)) return online ? '连不上在线模型，请检查网络后再试；也可以在设置里换回本地模式。' : '本地模型没有回应，请再说一次；一直这样的话重启 TooDesktop。'
    return '这次没有回答出来，请再说一次；一直这样的话可以在设置里检查模型。'
  }

  // ---------- speak ----------
  /** Speak each complete sentence as soon as it exists; a long run without a full stop is cut at its last comma. */
  private flush(all: boolean) {
    const turn = this.turn; if (!turn) return
    for (;;) {
      const end = turn.pending.search(/[。！？!?；;\n]/)
      let cut = end >= 0 ? end + 1 : -1
      if (cut < 0 && turn.pending.length > 40) { const comma = Math.max(turn.pending.lastIndexOf('，'), turn.pending.lastIndexOf(',')); if (comma >= 12) cut = comma + 1 }
      if (cut < 0) { if (all && turn.pending.trim()) { void this.say(turn.pending, this.generation); turn.pending = '' } return }
      const sentence = turn.pending.slice(0, cut); turn.pending = turn.pending.slice(cut)
      if (sentence.trim()) void this.say(sentence, this.generation)
    }
  }
  private say(text: string, generation: number) {
    const { mood, text: plain } = sentenceExpression(text)
    const spoken = plain.replace(/[*#`>~_]|（[^）]*）|\([^)]*\)/g, '').trim()
    const expression = mood ? this.o.character()?.expressions.find(e => e.mood === mood) : undefined
    if (!spoken || !this.settings.speak) { if (expression?.clip) { this.cue('expression', 'mood-' + expression.mood); this.emit() } return Promise.resolve() }
    this.saying++
    this.sayChain = this.sayChain.then(async () => {
      if (generation !== this.generation) return
      try {
        const speechId = await this.synthesize(spoken, expression?.voicePath)
        if (generation !== this.generation) return
        if (!this.speaking.size) void this.o.voice.request('pause', { on: true }).catch(() => {})
        this.speaking.add(speechId)
        this.value.speech = [...this.value.speech, { id: speechId, url: `too-tuling://speech/${speechId}.wav`, text: spoken, ...(expression?.clip ? { clipId: 'mood-' + expression.mood } : {}) } satisfies TulingSpeech]
        this.value.phase = 'speaking'; this.emit()
      } catch (error) { this.o.report(error); this.value.error = '声音没有生成出来：' + (error instanceof Error ? error.message : ''); this.emit() }
    }).finally(() => { this.saying--; this.settle() })
    return this.sayChain
  }
  /** 图零零's own voice when its model is there, else the voice engine's MeloTTS; both write speech/<id>.wav. */
  private async synthesize(text: string, moodVoice?: string) {
    const tts = this.speech('tts')
    if (tts.mode === 'online') {
      const id = randomUUID(), path = this.o.voice.speechPath(id)
      mkdirSync(dirname(path), { recursive: true })
      // A character's own online voice belongs to the user's service.
      const voice = this.o.character()?.onlineVoice
      await synthesizeOnline(voice ? { ...tts, voice } : tts, this.speechKey('tts'), text, path, AbortSignal.timeout(60_000), this.speechFetch())
      return id
    }
    // While a local picture is drawn her voice model stays unloaded: MeloTTS (CPU) speaks instead.
    if (this.o.clone.ready && !this.imageHold.held) {
      try { const id = randomUUID(); await this.o.clone.synthesize(text, this.o.voice.speechPath(id), moodVoice); return id }
      catch (error) { this.o.report(error) }
    }
    return (await this.o.voice.request<{ speechId: string }>('synthesize', { text })).speechId
  }
  /** Start (and warm up) the voice server ahead of the first sentence; failures fall back to MeloTTS. */
  private warmVoice() { return !this.imageHold.held && this.speech('tts').mode !== 'online' && this.o.clone.ready ? this.o.clone.ensure().catch(error => this.o.report(error)) : Promise.resolve() }
  /** The reply is over and nothing is left to say: back to listening / idle (a sentence that failed to synthesize too). */
  private settle() {
    if (this.speaking.size || this.saying || !this.replyDone || this.turn) return
    if (this.value.phase === 'thinking' || this.value.phase === 'speaking') { this.value.phase = this.value.listening ? 'awake' : 'off'; void this.o.voice.request('pause', { on: false }).catch(() => {}); this.emit() }
  }
  private played(id: string) {
    this.speaking.delete(id); this.value.speech = this.value.speech.filter(s => s.id !== id)
    if (!this.speaking.size && this.replyDone && !this.saying) {
      this.value.phase = this.value.listening ? 'awake' : 'off'
      void this.o.voice.request('pause', { on: false }).catch(() => {})
      if (this.value.cue.kind === 'action' || this.value.cue.kind === 'keyword' || this.value.cue.kind === 'wake') this.cue('idle')
    }
  }

  async close() { clearInterval(this.idleTimer); clearTimeout(this.lookBackTimer); clearTimeout(this.diaryTimer); this.embedder?.stop(); await this.interrupt().catch(() => {}); this.o.voice.stop(); this.o.small.stop(); this.o.clone.stop(); await this.agent?.close().catch(() => {}) }
}

/** A memory as the settings page shows it: the user is “你”. */
function memoryView(m: Memory): TulingMemory {
  return { id: m.id, kind: m.kind, text: forUser(m.text), updatedAt: m.updatedAt, createdAt: m.createdAt, ...(m.pinned ? { pinned: true } : {}), ...(m.due ? { due: m.due } : {}), ...(m.via ? { via: m.via } : {}) }
}
/**
 * One look-back's changes as lines in the chat: what she remembers now, what she forgot. An update that only raised
 * importance or set a day (same words) is not news to the user, so it is not shown (undo still puts it back).
 */
function noteView(n: MemoryNote): TulingMemoryNote {
  const lines = [...n.added.map(m => ({ kind: 'added' as const, text: forUser(m.text) })), ...n.updated.filter(u => u.after.text !== u.before.text).map(u => ({ kind: 'added' as const, text: forUser(u.after.text) })), ...n.removed.map(m => ({ kind: 'removed' as const, text: forUser(m.text) }))]
  return { id: n.id, at: n.at, lines: lines.slice(0, 4), more: Math.max(0, lines.length - 4) }
}
