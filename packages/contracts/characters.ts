import { z } from 'zod'
import { tulingCharacterPrefsSchema, type TulingCharacterPrefs } from './tuling.ts'

/**
 * Characters (docs/plans/characters-2026-11-20.md). 图零零 is built in and always available; users create their
 * own from a picture and / or a description, then add a persona, looks, outfits, videos, expressions and a voice.
 */
export const BUILTIN_CHARACTER = 'tuling'
export const characterIdSchema = z.string().regex(/^(tuling|char-[a-f0-9-]{36})$/)
const uuid = z.string().uuid()

/** Expressions: each sentence she says may carry one; its video plays and its voice reference is used. */
export const characterMoods = ['happy', 'shy', 'sad', 'angry', 'surprised', 'thinking'] as const
export type CharacterMood = (typeof characterMoods)[number]
export const characterMoodNames: Record<CharacterMood, string> = { happy: '开心', shy: '害羞', sad: '难过', angry: '生气', surprised: '惊讶', thinking: '思考' }

export const characterCardSchema = z.object({
  /** Who she is: background, personality, how she talks (second person, "你是……"). */
  persona: z.string().max(4000).default(''),
  /** Her first line on an empty conversation. */
  greeting: z.string().max(300).default(''),
  /** Example exchanges: the most reliable way to teach a model her tone. */
  examples: z.array(z.object({ user: z.string().trim().min(1).max(200), reply: z.string().trim().min(1).max(400) }).strict()).max(4).default([]),
}).strict()
export type CharacterCard = z.infer<typeof characterCardSchema>

export const characterExpressionSchema = z.object({ mood: z.enum(characterMoods), clipAssetId: uuid.optional(), voiceAssetId: uuid.optional() }).strict()
export type CharacterExpression = z.infer<typeof characterExpressionSchema>

export const characterSchema = z.object({
  id: characterIdSchema,
  name: z.string().trim().min(1).max(20),
  createdAt: z.string().max(40),
  /** Where the user started: a reference picture and / or a description (what AI writing builds on). */
  source: z.object({ imageAssetId: uuid.optional(), description: z.string().max(2000).default('') }).strict().default({ description: '' }),
  card: characterCardSchema.default({ persona: '', greeting: '', examples: [] }),
  /** The stage picture (chat page, character list) when there are no videos. */
  portraitAssetId: uuid.optional(),
  /** R057 (user 11-22: 「头像也需要单独生成」): her own head-and-shoulders picture for the character bar and chat. */
  avatarAssetId: uuid.optional(),
  /** Chat-stage videos: idle loops and named actions she plays when asked. */
  clips: z.object({
    idle: z.array(uuid).max(12).default([]),
    actions: z.array(z.object({ assetId: uuid, label: z.string().trim().min(1).max(12) }).strict()).max(24).default([]),
  }).strict().default({ idle: [], actions: [] }),
  expressions: z.array(characterExpressionSchema).max(characterMoods.length).default([])
    .refine(list => new Set(list.map(e => e.mood)).size === list.length, '每种表情只能有一组'),
  /**
   * Local voice: a clear 3–30 s recording to clone. Online voice: the provider's voice name. preset: kept for
   * character packages made by other builds; unused here.
   */
  voice: z.object({ referenceAssetId: uuid.optional(), online: z.string().trim().max(200).optional(), preset: z.string().regex(/^[A-Za-z0-9._-]{1,64}$/).optional() }).strict().default({}),
  /** The user confirmed the content is for personal use and theirs to use. */
  disclaimerAccepted: z.boolean().default(false),
  /** R027: 'draft' = the creation steps are not finished yet (shown as 草稿; she can be picked up again); absent = ready. */
  status: z.enum(['draft', 'ready']).optional(),
  /** R027: what 联网查资料 found about her (title and site), kept so the user can see where her persona came from. */
  sources: z.array(z.object({ title: z.string().trim().min(1).max(200), site: z.string().trim().max(200).default('') }).strict()).max(20).optional(),
  /** R027: her turnaround sheet (front / side / back), the reference that keeps every outfit and video the same person. */
  turnaroundAssetId: uuid.optional(),
}).strict()
export type Character = z.infer<typeof characterSchema>

/**
 * R027: an outfit's chat look (聊天形象 follows the outfit). Only the idle loop for now (user 11-21: 「聊天形象 待机就行」);
 * a character's own clips / expressions stay as her look for every outfit that has none of its own.
 */
export const characterChatLookSchema = z.object({ idle: z.array(uuid).max(12).default([]) }).strict()
export type CharacterChatLook = z.infer<typeof characterChatLookSchema>

export type CharacterSummary = {
  id: string; name: string; builtin: boolean; portrait?: string; /** Her own avatar picture (else the portrait is cropped). */ avatar?: string; greeting: string
  outfits: number; videos: number; expressions: number; hasVoice: boolean
  /** What is in place (the list shows it; a character works with only a name and a persona). */
  ready: { persona: boolean; portrait: boolean; videos: boolean; voice: boolean }
}
export type CharactersState = {
  active: string; list: CharacterSummary[]; /** Full records of the user's characters, for the editor. */ characters: Character[]; busy?: string
  /** Each character's default outfit (the first one, made from her picture). */
  defaultOutfits: Record<string, string>
  /** Chat looks by outfit id (built-in and the user's outfits alike). */
  outfitLooks: Record<string, CharacterChatLook>
  /** Each character's own settings ('tuling' = 图零零); the active one is also in TulingState.settings. */
  prefs: Record<string, TulingCharacterPrefs>
  /** R027 创建角色: generated pictures not chosen yet (newest last, at most 4 per kind), by character id. */
  candidates: Record<string, Partial<Record<CharacterImageKind, string[]>>>
  /** R027 第四期: her 形象 being made or made lately (聊天形象 idle loops, 桌面日常 clips), newest last. */
}

/** The editable part of a character (id and createdAt are owned by the library). */
export const characterDraftSchema = characterSchema.omit({ id: true, createdAt: true }).extend({ id: characterIdSchema.optional() })
export type CharacterDraft = z.infer<typeof characterDraftSchema>
export type CharacterDraftCard = { persona: string; greeting: string; examples: CharacterCard['examples'] }

export const characterGenerationPurposes = ['idle', 'action', 'expression', 'daily'] as const
/**
 * R027 创建角色: her turnaround sheet (front / side / back) and her cover (transparent full-body picture = her default
 * outfit); 第四期 衣橱「AI 做一套」: a new outfit drawn from her turnaround (the description goes in `appearance`).
 */
export const characterImageKinds = ['turnaround', 'cover', 'avatar', 'outfit'] as const
export type CharacterImageKind = (typeof characterImageKinds)[number]
/** Generated pictures kept per kind until one is chosen (older ones leave the library). */
export const CHARACTER_CANDIDATES = 4
export const characterCommandSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('character.save'), character: characterDraftSchema }).strict(),
  z.object({ type: z.literal('character.remove'), id: characterIdSchema }).strict(),
  z.object({ type: z.literal('character.activate'), id: characterIdSchema }).strict(),
  /** Save as a .toochar package (file dialog). */
  z.object({ type: z.literal('character.export'), id: characterIdSchema }).strict(),
  /** Add characters from .toochar packages (file dialog, or dropped paths). */
  z.object({ type: z.literal('character.import'), paths: z.array(z.string().min(3).max(1024)).max(10).optional() }).strict(),
  /** Persona, greeting and examples from a name, a description and (with a vision model) the picture. */
  z.object({ type: z.literal('character.draft'), name: z.string().trim().min(1).max(20), description: z.string().trim().max(2000), imageAssetId: uuid.optional() }).strict(),
  /**
   * R027: her voice from a recording the page converted to WAV (uploaded audio of any common format, or recorded in the
   * app). consent: the user confirmed it is their own voice or used with the speaker's permission.
   */
  z.object({ type: z.literal('character.voice.save'), id: characterIdSchema, wav: z.string().min(100).max(4_000_000), name: z.string().trim().min(1).max(60), consent: z.literal(true) }).strict(),
  /** R027: her own settings while she is not the active character (the active one changes through tuling configure). */
  z.object({ type: z.literal('character.prefs'), id: characterIdSchema, prefs: tulingCharacterPrefsSchema }).strict(),
  /** R027: the chat look of one of her outfits (built-in outfits for 图零零); an empty idle list removes it. */
  z.object({ type: z.literal('character.outfit.look'), id: characterIdSchema, outfitId: z.string().min(1).max(80), look: characterChatLookSchema }).strict(),
  /** An AI 创作 project for one of her videos (portrait as the first frame), opened on the 创作 page. */
  z.object({ type: z.literal('character.generation'), id: characterIdSchema, purpose: z.enum(characterGenerationPurposes), mood: z.enum(characterMoods).optional(), hint: z.string().trim().max(200).optional() }).strict(),
  /** R027 外观描述: what she looks like, written by the chat model of the current way from her name, intro and persona. */
  z.object({ type: z.literal('character.appearance'), name: z.string().trim().min(1).max(20), intro: z.string().trim().max(2000), persona: z.string().trim().max(4000).optional() }).strict(),
  /**
   * R027 角色图 (local picture model): a turnaround sheet or her cover from the generation template, her appearance and her reference
   * pictures (cover: the turnaround). The result joins her candidates; model overrides the template's (same kind of picture).
   */
  z.object({ type: z.literal('character.image'), id: characterIdSchema, kind: z.enum(characterImageKinds), appearance: z.string().trim().max(1000), model: z.string().regex(/^[A-Za-z0-9._-]{1,80}$/).optional(), anime: z.boolean().optional(), /** D014 换装: a picture of the clothes to draw on her (outfit only). */ referenceAssetId: uuid.optional() }).strict(),
  /** R027: use one of her candidates (cover = her picture and her default outfit). */
  z.object({ type: z.literal('character.image.use'), id: characterIdSchema, kind: z.enum(characterImageKinds), assetId: uuid }).strict(),
])
export type CharacterCommand = z.infer<typeof characterCommandSchema>
export type CharacterGenerationResult = { projectId: string }
export type CharacterImportResult = { added: string[] }
export type CharacterImageResult = { assetId: string }
export type CharacterVoiceResult = { assetId: string; seconds: number }
export type CharacterExportResult = { cancelled: true } | { cancelled: false; path: string; files: number }
