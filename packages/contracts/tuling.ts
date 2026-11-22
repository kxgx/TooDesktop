import { z } from 'zod'

// 图零零 voice / video chat (main window page "和图零零聊天").
export type TulingPhase = 'off' | 'sleeping' | 'awake' | 'hearing' | 'thinking' | 'speaking'
export type TulingMessage = { id: string; role: 'user' | 'assistant'; text: string; at: number; action?: string }
/** What the stage plays now. seq changes on every new cue so the same clip can be replayed. */
export type TulingCue = { seq: number; kind: 'idle' | 'sleep' | 'wake' | 'action' | 'keyword' | 'expression'; clipId: string }
export type TulingSpeech = { id: string; url: string; text: string; /** The expression video to show while this line plays. */ clipId?: string }
/** fade (R045): seconds before this clip ends that the next one starts, cross-fading over it (a loop whose ends do not match). */
export type TulingClip = { id: string; url: string; start: number; end: number; label?: string; custom?: boolean; fade?: number }
export type TulingClips = { idle: TulingClip[]; sleep?: TulingClip; wake?: TulingClip; actions: TulingClip[]; keywords: TulingClip[]; /** Expression videos (id "mood-<mood>"), played with the line that carries the mood. */ expressions?: TulingClip[]; /** The character's picture: the stage shows it when she has no videos yet. */ portrait?: string }

const onlineSpeechSchema = z.object({
  mode: z.enum(['local', 'online']),
  /** Which preset the user picked (onlineVoiceServices); 'custom' = any service with the same protocol. */
  service: z.string().max(40),
  baseUrl: z.string().trim().max(500).refine(v => !v || /^https?:\/\//.test(v), '接口地址要以 http:// 或 https:// 开头'),
  model: z.string().trim().max(160),
  voice: z.string().trim().max(200),
}).strict()
export type TulingOnlineSpeech = z.infer<typeof onlineSpeechSchema>
export const tulingSettingsSchema = z.object({
  version: z.literal(1),
  /**
   * 本地 = the bundled local model (models/llm); 自定义在线 (online) = modelId, one of the user's own online connections.
   */
  mode: z.enum(['local', 'online']).default('local'),
  modelId: z.string().min(1).max(80),
  useWake: z.boolean(),
  wakeWords: z.array(z.string().trim().min(2).max(8).regex(/^\p{Script=Han}+$/u)).min(1).max(8),
  /** R027: the user chose these wake words themself (they no longer follow the character's name). */
  wakeCustom: z.boolean().default(false),
  speak: z.boolean(),
  /** How much she may do on this computer: chat only, act after the user agrees each time, or act freely. */
  permission: z.enum(['chat', 'confirm', 'full']).default('confirm'),
  /** Persona preset (tuling-persona.ts) or 'custom' with the user's own text. */
  persona: z.enum(['tuling', 'gentle', 'buddy', 'tease', 'focus', 'tsundere', 'senpai', 'chuuni', 'storyteller', 'custom']).default('tuling'),
  customPersona: z.string().max(4000).default(''),
  /** Actions the user taught her from their own videos (AI 生成 or imported): she plays them like the built-in ones. */
  /** Load the local model and her voice in the background shortly after TooDesktop starts, so the first answer is quick. */
  preheat: z.boolean().default(true),
  customActions: z.array(z.object({ id: z.string().uuid(), assetId: z.string().uuid(), label: z.string().trim().min(1).max(12) }).strict()).max(24).default([]),
  /** 听懂你说话: the local recognizer, or the user's online service (OpenAI-compatible /audio/transcriptions). */
  asr: onlineSpeechSchema.default({ mode: 'local', service: 'siliconflow', baseUrl: '', model: '', voice: '' }),
  /** 她的声音: the local voice, or the user's online service (OpenAI-compatible /audio/speech, WAV). */
  tts: onlineSpeechSchema.default({ mode: 'local', service: 'siliconflow', baseUrl: '', model: '', voice: '' }),
  /** Microphone / speaker by their Windows name; empty = the system default. Used by voice chat and the orb. */
  /** How she calls the user and what she knows about them (Shinsekai-style user card). */
  userName: z.string().trim().max(12).default(''),
  userProfile: z.string().trim().max(300).default(''),
  /** She says hello first when you come back after a while (at most twice a day). */
  greetings: z.boolean().default(true),
  microphone: z.string().max(300).default(''),
  speaker: z.string().max(300).default(''),
  /** The first-run setup (运行方式 → 模型与服务 → 音频设备) was finished or skipped; false shows it on the next start. */
  setupDone: z.boolean().default(false),
}).strict()
export type TulingSettings = z.infer<typeof tulingSettingsSchema>
/**
 * R027: settings that belong to one character (each character keeps her own; switching characters switches them).
 * The rest of TulingSettings is the same for every character (way, models, devices, preheat).
 */
export const characterPrefKeys = ['useWake', 'wakeWords', 'wakeCustom', 'speak', 'permission', 'userName', 'userProfile', 'greetings'] as const
/** 图零零's own settings (her persona preset and the actions taught in 设置): kept with her, whoever is active. */
export const builtinPrefKeys = ['persona', 'customPersona', 'customActions'] as const
const settingShape = tulingSettingsSchema.shape
/** Stored as given (no defaults filled in): a key that is absent is taken from the current settings when she starts. */
export const tulingCharacterPrefsSchema = z.object({
  useWake: settingShape.useWake, wakeWords: settingShape.wakeWords, wakeCustom: settingShape.wakeCustom.unwrap(), speak: settingShape.speak, permission: settingShape.permission.unwrap(),
  userName: settingShape.userName.unwrap(), userProfile: settingShape.userProfile.unwrap(), greetings: settingShape.greetings.unwrap(),
  persona: settingShape.persona.unwrap(), customPersona: settingShape.customPersona.unwrap(), customActions: settingShape.customActions.unwrap(),
}).partial().strict()
export type TulingCharacterPrefs = z.infer<typeof tulingCharacterPrefsSchema>
/** 她能做多少事 — shown in the chat header and Settings → 图零零. */
export const tulingPermissions: { id: TulingSettings['permission']; name: string; hint: string }[] = [
  { id: 'chat', name: '只聊天', hint: '只陪你聊天，不碰电脑' },
  { id: 'confirm', name: '每次先问我', hint: '换壁纸、开游戏、整理文件前先问你' },
  { id: 'full', name: '放手做', hint: '按你的话直接去做，不再询问' },
]
export const tulingPersonas: { id: TulingSettings['persona']; name: string; hint: string }[] = [
  { id: 'tuling', name: '图零零', hint: '好奇活泼、爱撒娇的小家伙（默认）' },
  { id: 'gentle', name: '温柔陪伴', hint: '耐心温柔，适合聊心事、陪伴放松' },
  { id: 'buddy', name: '元气搭子', hint: '热情有梗，像一起玩的好朋友' },
  { id: 'tease', name: '毒舌损友', hint: '嘴上不饶人，心里很关心你' },
  { id: 'focus', name: '专注助手', hint: '回答简洁实用，少闲聊' },
  { id: 'tsundere', name: '傲娇小姐', hint: '嘴硬心软，关心你却不肯承认' },
  { id: 'senpai', name: '知性学姐', hint: '博学从容，爱讲道理也爱照顾人' },
  { id: 'chuuni', name: '中二魔法少女', hint: '自称封印着力量，说话充满仪式感' },
  { id: 'storyteller', name: '故事大王', hint: '什么都能编成小故事讲给你听' },
  { id: 'custom', name: '自定义', hint: '按你写的设定说话' },
]

export type TulingState = {
  /** Grows with every snapshot: a reply that arrives after a newer event must not roll the page back. */
  rev: number
  /**
   * Long-term memory of the active character (R040): how many items, a revision that changes with them, the
   * switch (off = nothing read or written), whether the chat shows “TA 记住了…” notes, the one-time explanation, and
   * the notes for this page's messages.
   */
  memory: { count: number; revision: number; enabled: boolean; receipts: boolean; intro: boolean; notes: TulingMemoryNote[] }
  /** Who she is right now (角色): the chat page title, the empty-chat greeting and when to reload the stage. */
  character: { id: string; name: string; greeting: string; portrait?: string; /** R057: her own avatar picture (chat rows use it before the cropped portrait). */ avatar?: string; /** R027: the worn outfit's chat look; the stage reloads its videos when this changes. */ look?: string }
  phase: TulingPhase
  listening: boolean
  messages: TulingMessage[]
  /** The reply being written right now (shown as a live bubble and subtitle). */
  partial: string
  cue: TulingCue
  /** Sentences ready to play, in order; the page reports each one back with "played". */
  speech: TulingSpeech[]
  engine: { ready: boolean; missing: string[] }
  settings: TulingSettings
  /** Whether an API key is saved for each online speech service (the keys themselves stay in the main process). */
  voiceKeys: { asr: boolean; tts: boolean }
  error?: string
  /** A calm progress note (e.g. the local model is loading for the first time). */
  notice?: string
  /** A model file being put in place (model-import). */
  importing?: { name: string; stage: string; progress: number }
  /** R048 一键下载: the local models being downloaded (sizes, progress, speed); kept after it ends until the next start. */
  downloading?: TulingDownloadState
  /** R060 本地生图: whether local image generation can run, else one line for the button (下载 when canDownload). */
  localImage?: { ready: boolean; note?: string; canDownload?: boolean }
  /** 需要确认: what she wants to do right now, waiting for 好的 / 不要. */
  confirm?: { id: string; label: string; summary: string }
}

export const tulingCommand = z.discriminatedUnion('type', [
  z.object({ type: z.literal('state') }).strict(),
  z.object({ type: z.literal('clips') }).strict(),
  z.object({ type: z.literal('send'), text: z.string().trim().min(1).max(2000) }).strict(),
  z.object({ type: z.literal('listen'), on: z.boolean() }).strict(),
  z.object({ type: z.literal('played'), id: z.string().uuid() }).strict(),
  z.object({ type: z.literal('stop') }).strict(),
  z.object({ type: z.literal('clear') }).strict(),
  /** The user's answer to her confirmation request. */
  z.object({ type: z.literal('confirm'), id: z.string().uuid(), allow: z.boolean() }).strict(),
  z.object({ type: z.literal('configure'), settings: tulingSettingsSchema }).strict(),
  z.object({ type: z.literal('models') }).strict(),
  /** The user's own online model (OpenAI-compatible endpoint + their API key). */
  z.object({ type: z.literal('online-save'), id: z.string().uuid().optional(), name: z.string().trim().min(1).max(60), baseUrl: z.string().trim().url().max(500), model: z.string().trim().min(1).max(160), apiKey: z.string().max(400).optional() }).strict(),
  z.object({ type: z.literal('online-test'), id: z.string().uuid() }).strict(),
  /** Which model files are in place (nothing is downloaded by the app; the page explains where to get them). */
  z.object({ type: z.literal('model-status') }).strict(),
  z.object({ type: z.literal('open-models') }).strict(),
  z.object({ type: z.literal('online-remove'), id: z.string().uuid() }).strict(),
  /** Put downloaded model files in place: dropped paths, or a file dialog when none are given. */
  z.object({ type: z.literal('model-import'), paths: z.array(z.string().min(3).max(1024)).max(20).optional() }).strict(),
  /** R048 一键下载: plan (what this PC needs, sizes, disk), start (or resume), pause. */
  z.object({ type: z.literal('model-download'), action: z.enum(['plan', 'start', 'pause']) }).strict(),
  /** Which of these dropped files are TooDesktop model packs (reads only the zip directory). */
  z.object({ type: z.literal('model-pack-probe'), paths: z.array(z.string().min(3).max(1024)).max(20) }).strict(),
  z.object({ type: z.literal('action-add'), assetId: z.string().uuid(), label: z.string().trim().min(1).max(12) }).strict(),
  z.object({ type: z.literal('action-remove'), id: z.string().uuid() }).strict(),
  /** API key for the online speech services (stored encrypted, never sent back to the page); empty clears it. */
  z.object({ type: z.literal('voice-key'), which: z.enum(['asr', 'tts']), key: z.string().max(400) }).strict(),
  /** Try the online speech service with the current settings: tts says a sentence, asr recognizes a sample. */
  z.object({ type: z.literal('voice-test'), which: z.enum(['asr', 'tts']) }).strict(),
  /** The microphones Windows has right now (names), for 设置 → 对话与语音 → 麦克风. */
  z.object({ type: z.literal('microphones') }).strict(),
  /** The chat page opened: she may say hello first (after a while away, at most twice a day). */
  z.object({ type: z.literal('greet') }).strict(),
  /** What the active character remembers about the user: list, correct, remove, clear. */
  z.object({ type: z.literal('memory-list') }).strict(),
  z.object({ type: z.literal('memory-edit'), id: z.string().uuid(), text: z.string().trim().min(1).max(200) }).strict(),
  z.object({ type: z.literal('memory-remove'), id: z.string().uuid() }).strict(),
  z.object({ type: z.literal('memory-clear') }).strict(),
  /** 撤销 right after removing one in 记忆 (only the last removed memory). */
  z.object({ type: z.literal('memory-restore'), id: z.string().uuid() }).strict(),
  /** 告诉 TA 一件事: the user's own sentence. */
  z.object({ type: z.literal('memory-add'), text: z.string().trim().min(1).max(200) }).strict(),
  /** 一定记住: only the user changes or removes a pinned memory. */
  z.object({ type: z.literal('memory-pin'), id: z.string().uuid(), pinned: z.boolean() }).strict(),
  /** 撤销 on a “TA 记住了…” note in the chat. */
  z.object({ type: z.literal('memory-undo'), note: z.string().uuid() }).strict(),
  /** The switch, the chat notes and the one-time explanation (introduced = it was seen). */
  /** TA 眼中的你: the user's correction of the daily summary (empty clears it). */
  z.object({ type: z.literal('memory-relationship'), text: z.string().trim().max(300) }).strict(),
  z.object({ type: z.literal('memory-options'), enabled: z.boolean().optional(), receipts: z.boolean().optional(), introduced: z.literal(true).optional() }).strict(),
  /** 让 AI 帮我写: turn a rough idea into a full persona with the chat model (the user edits it before saving). */
  z.object({ type: z.literal('persona-draft'), idea: z.string().trim().min(1).max(600) }).strict(),
  /** R039 说需求，AI 帮你写: a picture or video prompt from what the user wants (and the current prompt to revise). */
  z.object({ type: z.literal('prompt-draft'), kind: z.enum(['image', 'video']), need: z.string().trim().min(1).max(600), current: z.string().max(4000).optional() }).strict(),
])
/**
 * Presets for online speech. Every one speaks the OpenAI audio protocol (POST /audio/transcriptions with a WAV
 * file, POST /audio/speech returning WAV), so 自定义 works with any provider that follows it.
 */
export const onlineVoiceServices = [
  { id: 'siliconflow', name: '硅基流动', baseUrl: 'https://api.siliconflow.cn/v1', asrModel: 'FunAudioLLM/SenseVoiceSmall', ttsModel: 'FunAudioLLM/CosyVoice2-0.5B', voice: 'FunAudioLLM/CosyVoice2-0.5B:anna' },
  { id: 'openai', name: 'OpenAI', baseUrl: 'https://api.openai.com/v1', asrModel: 'gpt-4o-mini-transcribe', ttsModel: 'gpt-4o-mini-tts', voice: 'nova' },
  { id: 'custom', name: '自定义（OpenAI 语音接口）', baseUrl: '', asrModel: '', ttsModel: '', voice: '' },
] as const
/** Presets for 在线: the user only picks a service, types the model name and pastes their key. */
export const onlineServices = [
  { id: 'deepseek', name: 'DeepSeek', baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
  { id: 'bailian', name: '阿里云百炼', baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1', model: 'qwen-plus' },
  { id: 'openai', name: 'OpenAI', baseUrl: 'https://api.openai.com/v1', model: 'gpt-4.1-mini' },
  { id: 'custom', name: '其他（OpenAI 兼容接口）', baseUrl: '', model: '' },
] as const
export type TulingCommand = z.infer<typeof tulingCommand>
export type TulingModel = { id: string; name: string; baseUrl: string; model: string; hasKey: boolean }
export type TulingModelFile = { id: 'llm' | 'asr' | 'vad' | 'wake' | 'tts' | 'voice' | 'image'; ready: boolean; missing?: string }
/** What this PC has, for recommending model sizes (read from the bundled llama.cpp's device list). */
export type TulingHardware = { gpu?: string; vramGb?: number; ramGb: number }
/** R048 一键下载: one file — bytes here already (have), where it comes from, and how it is going. */
export type TulingDownloadRow = { id: string; kind: 'llm' | 'asr' | 'tts' | 'voice' | 'image'; file: string; bytes: number; have: number; license?: string; source?: string; state?: 'waiting' | 'running' | 'verifying' | 'installing' | 'done' | 'failed'; error?: string }
/** What 一键下载 would get on this PC: rows, sizes, and whether the disk (folder = its drive) holds it. */
export type TulingDownloadPlan = { rows: TulingDownloadRow[]; totalBytes: number; remainingBytes: number; needBytes: number; freeBytes: number; enough: boolean; folder: string }
export type TulingDownloadState = { phase: 'running' | 'paused' | 'done' | 'failed'; rows: TulingDownloadRow[]; totalBytes: number; completedBytes: number; bytesPerSecond: number }
export type TulingImportResult = { imported: { name: string; kind: string }[]; skipped: { name: string; reason: string }[]; /** A model pack also brought local video generation (H3). */ generation?: boolean }
export type TulingMemory = { id: string; kind: 'profile' | 'promise' | 'event' | 'diary'; text: string; updatedAt: string; createdAt: string; pinned?: boolean; /** A promise's day, YYYY-MM-DD. */ due?: string; via?: 'chat' | 'orb' | 'manual' }
/** “TA 记住了…” in the chat: what one look-back changed (at most four lines, `more` beyond them). */
export type TulingMemoryNote = { id: string; at: number; lines: { kind: 'added' | 'removed'; text: string }[]; more: number }
export type TulingReply = { ok: true; /** voice-test (她的声音): the test sentence to play. */ speechUrl?: string; memories?: TulingMemory[]; /** memory-list: TA 眼中的你 (empty until the first daily tidy-up). */ relationship?: string; microphones?: string[]; /** persona-draft */ draft?: string; packs?: string[]; state: TulingState; clips?: TulingClips; models?: TulingModel[]; detail?: string; local?: { ready: boolean; missing?: string }; files?: TulingModelFile[]; modelsDir?: string; hardware?: TulingHardware; chatModel?: string; imported?: TulingImportResult; download?: TulingDownloadPlan } | { ok: false; error: string }
