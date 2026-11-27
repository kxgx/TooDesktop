import { z } from 'zod'
import { mousePointSchema, mouseSequenceIssues } from './mouse.ts'
export type { MousePoint } from './mouse.ts'
import { assistantCommands, type AssistantUpdate } from './assistant.ts'
import {rpsCommands,type RpsState,type RpsPresentation} from './rps.ts'
import { characterCommandSchema, type CharactersState } from './characters.ts'
export type {RpsState,RpsPresentation,RpsMove,RpsClip,RpsOutcome,RpsMedia,RpsSubtitleCue} from './rps.ts'
const uuid = z.string().uuid()
export const regionSchema = z.object({ x: z.number().min(0).max(1), y: z.number().min(0).max(1), width: z.number().positive().max(1), height: z.number().positive().max(1) }).strict().refine(r => r.x + r.width <= 1.000001 && r.y + r.height <= 1.000001, '区域超出桌面')
const actionBase = { id: uuid, atMs: z.number().int().min(0), trackId: z.string().min(1).max(80).optional() }
export const iconMotionSchema = z.object({
  preset: z.enum(['legacy', 'drop', 'explode', 'shockwave', 'wind', 'float', 'custom']),
  emitter: z.enum(['directional', 'radial', 'horizontal-radial']),
  speed: z.number().min(0).max(3),
  angleDeg: z.number().min(-180).max(180),
  spreadDeg: z.number().min(0).max(180),
  gravity: z.number().min(0).max(4),
  drag: z.number().min(0).max(4),
  spin: z.number().min(0).max(4),
  restitution: z.number().min(0).max(0.9)
}).strict()
export const legacyIconMotion = { preset: 'legacy', emitter: 'directional', speed: 0, angleDeg: 90, spreadDeg: 0, gravity: 1, drag: 0, spin: 0, restitution: 0.2 } as const
export const fallSchema = z.object({ ...actionBase, kind: z.literal('icons-fall'), region: regionSchema, coordinateSpace: z.enum(['primary', 'desktop']).optional(), durationMs: z.number().int().min(200).max(10000), staggerMs: z.number().int().min(0).max(2000), order: z.enum(['left-to-right', 'right-to-left', 'top-to-bottom', 'bottom-to-top', 'random', 'center-out']), style: z.enum(['gravity', 'tumble', 'float', 'bounce', 'dissolve']), direction: z.enum(['down', 'left', 'right']), strength: z.number().min(0.2).max(3), seed: z.number().int().min(0).max(2147483647), settleAtBottom: z.boolean().default(false), motion: iconMotionSchema.default(legacyIconMotion) }).strict()
export const forceFieldSchema = z.object({ ...actionBase, kind: z.literal('force-field'), durationMs: z.number().int().min(200), region: regionSchema, coordinateSpace: z.enum(['primary', 'desktop']).optional(), shape: z.enum(['rectangle','ellipse']), forceType: z.enum(['directional','attract','repel']), strength: z.number().min(0).max(8), angleDeg: z.number().min(-180).max(180), center: z.object({ x:z.number().min(0).max(1), y:z.number().min(0).max(1) }).strict(), feather: z.number().min(0).max(1), damping: z.number().min(0).max(12) }).strict()
export type ForceFieldAction = z.infer<typeof forceFieldSchema>
export const windowBoundsSchema = z.object({ x: z.number().min(0).max(.95), y: z.number().min(0).max(.95), width: z.number().min(.2).max(1), height: z.number().min(.2).max(1) }).strict().refine(r => r.x + r.width <= 1.000001 && r.y + r.height <= 1.000001, '窗口超出主屏工作区')
export const windowActionSchema = z.object({ ...actionBase, kind: z.enum(['window-open', 'window-close', 'window-move', 'window-minimize', 'window-maximize', 'window-restore']), target: z.literal('this-pc'), bounds: windowBoundsSchema, durationMs: z.number().int().min(200).max(10000), easing: z.enum(['linear', 'smooth']) }).strict()
export function windowTimelineIssues(actions: { kind: string; atMs: number }[]) {
  const windows = actions.map((action, index) => ({ ...action, index })).filter(a => a.kind.startsWith('window-')).sort((a, b) => a.atMs - b.atMs || a.index - b.index)
  if (!windows.length) return []
  if (windows.filter(a => a.kind === 'window-open').length !== 1 || windows[0].kind !== 'window-open') return ['窗口动作需要先添加一次“打开此电脑”。']
  const close = windows.findIndex(a => a.kind === 'window-close')
  return close >= 0 && close !== windows.length - 1 ? ['关闭此电脑之后不能继续操作该窗口，请把关闭动作移到最后。'] : []
}
export type WindowAction = z.infer<typeof windowActionSchema>
export const mouseActionSchema = z.object({ ...actionBase, kind: z.literal('mouse-sequence'), durationMs: z.number().int().min(200), points: z.array(mousePointSchema).min(2).max(2048) }).strict()
export type MouseAction = z.infer<typeof mouseActionSchema>
export const actionSchema = z.discriminatedUnion('kind', [z.object({ ...actionBase, kind: z.enum(['hide-icons', 'show-icons', 'show-desktop', 'restore-windows']) }).strict(), fallSchema, forceFieldSchema, windowActionSchema, mouseActionSchema])
export type DesktopAction = z.infer<typeof actionSchema>
export type FallAction = z.infer<typeof fallSchema>
export type IconMotion = z.infer<typeof iconMotionSchema>
export const eventTrackSchema = z.object({ id: z.string().min(1).max(80), group: z.enum(['windows', 'this-pc', 'icons', 'animation', 'mouse', 'field']), name: z.string().trim().min(1).max(60), locked: z.boolean() }).strict()
export type EventTrack = z.infer<typeof eventTrackSchema>
export const videoClipSchema = z.object({ id: uuid, assetId: uuid, atMs: z.number().int().min(0), inMs: z.number().int().min(0), durationMs: z.number().int().min(100) }).strict()
export type VideoClip = z.infer<typeof videoClipSchema>
export const videoEditingSchema = z.object({ autoJoin:z.boolean(), tailMs:z.number().int().min(0), gapFill:z.enum(['hold','black']) }).strict()
export const actionLinkSchema = z.object({actionId:uuid,clipId:uuid,sourceMs:z.number().int().min(0)}).strict()
export const draftSchema = z.object({ id: uuid, name: z.string().trim().max(120), assetId: uuid.nullable(), videoClips: z.array(videoClipSchema).max(32).optional(), videoEditing:videoEditingSchema.optional(), actionLinks:z.array(actionLinkSchema).max(64).optional(), durationMs: z.number().int().min(500), actions: z.array(actionSchema).max(64), tracks: z.array(eventTrackSchema).max(128).optional(), fit: z.enum(['cover', 'contain']), muted: z.boolean() }).strict()
export const eventSpecSchema = draftSchema.superRefine((e, ctx) => {
  if (!e.name) ctx.addIssue({ code: 'custom', message: '请为事件命名' })
  if (e.videoClips ? !e.videoClips.length : !e.assetId) ctx.addIssue({ code: 'custom', message: '请向时间线添加视频片段' })
  if (e.videoClips) {
    const clips = [...e.videoClips].sort((a,b) => a.atMs - b.atMs)
    if (new Set(clips.map(c=>c.id)).size !== clips.length) ctx.addIssue({code:'custom',message:'视频片段 ID 重复'})
    for (let i=0;i<clips.length;i++) {
      if (!Number.isSafeInteger(clips[i].atMs+clips[i].durationMs)||!Number.isSafeInteger(clips[i].inMs+clips[i].durationMs)) ctx.addIssue({code:'custom',message:'视频时间超出可精确表示的范围'})
      if (clips[i].atMs + clips[i].durationMs > e.durationMs) ctx.addIssue({code:'custom',message:'视频片段超出演出时长'})
      if (i && clips[i-1].atMs + clips[i-1].durationMs > clips[i].atMs) ctx.addIssue({code:'custom',message:'同一视频轨道的片段不能重叠'})
    }
  }
  if (new Set(e.actions.map(a => a.id)).size !== e.actions.length) ctx.addIssue({ code: 'custom', message: '动作 ID 重复' })
  if(new Set(e.actionLinks?.map(l=>l.actionId)).size!==(e.actionLinks?.length||0))ctx.addIssue({code:'custom',message:'动作关联重复'})
  for(const link of e.actionLinks||[]){const action=e.actions.find(a=>a.id===link.actionId),clip=e.videoClips?.find(c=>c.id===link.clipId);if(!action||!clip||link.sourceMs<clip.inMs||link.sourceMs>=clip.inMs+clip.durationMs||action.atMs!==clip.atMs+link.sourceMs-clip.inMs)ctx.addIssue({code:'custom',message:'动作与关联视频的时间不一致，请重新关联或改为整场时间'})}
  for (const a of e.actions) if (a.atMs >= e.durationMs) ctx.addIssue({ code: 'custom', message: '动作必须位于演出时长内' })
  for (const issue of [...windowTimelineIssues(e.actions), ...mouseSequenceIssues(e.actions, e.durationMs)]) ctx.addIssue({ code: 'custom', message: issue })
  for (const a of e.actions) if ('durationMs' in a && !Number.isSafeInteger(a.atMs + a.durationMs)) ctx.addIssue({code:'custom',message:'动作时间超出可精确表示的范围'})
  for (const a of e.actions) if (a.kind === 'force-field' && a.atMs + a.durationMs > e.durationMs) ctx.addIssue({code:'custom',message:'力场超出演出范围'})
  for (const a of e.actions) if (a.kind === 'window-move' && a.atMs + a.durationMs > e.durationMs) ctx.addIssue({ code: 'custom', message: '窗口移动超出演出范围' })
  for (const a of e.actions) if (a.kind === 'icons-fall' && a.atMs + a.durationMs > e.durationMs) ctx.addIssue({ code: 'custom', message: '图标动画的单图标时长超出演出范围' })
})
export type EventDraft = z.infer<typeof draftSchema>
export type PublishedEvent = { revisionId: string; revision: number; publishedAt: string; spec: EventDraft }
export type DraftRecord = { spec: EventDraft; updatedAt: string }
/** builtin: the first-start import of the bundled outfit videos (not started by the user, cannot be cancelled). */
export type EventPackageState = { operation: 'import' | 'export'; stage: string; progress: number; builtin?: boolean }
export type EventPackageResult = { cancelled: true } | { cancelled: false; name: string; source: 'draft' | 'published'; draftId: string; revisionId?: string }
export const eventPackageSchema = z.object({
  format: z.literal('toodesktop-event'), version: z.literal(1), appVersion: z.string().max(80), exportedAt: z.string().datetime(),
  source: z.enum(['draft', 'published']), spec: draftSchema,
  media: z.object({ id: uuid, name: z.string().min(1).max(255), file: z.string().regex(/^media\.(png|jpg|jpeg|webp|mp4|webm|mov|wav|mp3|flac|m4a|aac|ogg)$/), bytes: z.number().int().positive().max(8 * 1024 ** 3), sha256: z.string().regex(/^[a-f0-9]{64}$/), previewBytes: z.number().int().positive().max(16 * 1024 ** 2), previewSha256: z.string().regex(/^[a-f0-9]{64}$/) }).strict().nullable()
}).strict().refine(value => value.spec.assetId ? value.media?.id === value.spec.assetId : value.media === null, '作品包引用的素材不完整')
export type EventPackageManifest = z.infer<typeof eventPackageSchema>
const packagedMediaSchema = z.object({ id:uuid,name:z.string().min(1).max(255),file:z.string().regex(/^media-[a-f0-9-]{36}\.(png|jpg|jpeg|webp|mp4|webm|mov|wav|mp3|flac|m4a|aac|ogg)$/),preview:z.string().regex(/^preview-[a-f0-9-]{36}\.png$/),bytes:z.number().int().positive().max(8*1024**3),sha256:z.string().regex(/^[a-f0-9]{64}$/),previewBytes:z.number().int().positive().max(16*1024**2),previewSha256:z.string().regex(/^[a-f0-9]{64}$/) }).strict()
export const eventPackageV2Schema=z.object({format:z.literal('toodesktop-event'),version:z.literal(2),appVersion:z.string().max(80),exportedAt:z.string().datetime(),source:z.enum(['draft','published']),spec:draftSchema,media:z.array(packagedMediaSchema).max(32)}).strict().superRefine((v,ctx)=>{
 const refs=new Set(v.spec.videoClips?v.spec.videoClips.map(c=>c.assetId):v.spec.assetId?[v.spec.assetId]:[])
 if(new Set(v.media.map(m=>m.id)).size!==v.media.length||v.media.length!==refs.size||v.media.some(m=>!refs.has(m.id)))ctx.addIssue({code:'custom',message:'作品包素材引用不完整或重复'})
 if(new Set(v.media.flatMap(m=>[m.file,m.preview])).size!==v.media.length*2)ctx.addIssue({code:'custom',message:'作品包文件名重复'})
 if(v.media.reduce((sum,m)=>sum+m.bytes,0)>8*1024**3)ctx.addIssue({code:'custom',message:'作品包媒体总量超过8GB'})
})
export type Asset = { id: string; name: string; kind: 'image' | 'video' | 'audio'; createdAt: string; bytes: number; width: number; height: number; durationMs: number | null; url: string; thumbnail: string; source: 'import' | 'sample' | 'generated'; derivation?: { assetId: string; operation: 'frame' | 'crop' | 'trim'; startMs: number; endMs?: number; region?: { x: number; y: number; width: number; height: number } } }
export const wallpaperLayoutSchema = z.enum(['single', 'duplicate', 'span', 'per-display'])
export const wallpaperFitSchema = z.enum(['cover', 'contain', 'stretch', 'center'])
export const wallpaperAssignmentSchema = z.object({ displayId: z.string().min(1).max(100), assetId: uuid }).strict()
export const settingsSchema = z.object({
  wallpaperId: uuid.nullable(),
  wallpaperLayout: wallpaperLayoutSchema.default('single'),
  wallpaperFit: wallpaperFitSchema.default('cover'),
  wallpaperDisplayId: z.string().min(1).max(100).nullable().default(null),
  wallpaperAssignments: z.array(wallpaperAssignmentSchema).max(32).default([]),
  paused: z.boolean(),
  volume: z.number().int().min(0).max(100),
  rotationIds: z.array(uuid).max(100),
  rotationMinutes: z.number().min(0).max(1440),
  reduceMotion: z.boolean()
}).strict()
export type Settings = z.infer<typeof settingsSchema>
export const desktopModeSchema = z.enum(['wallpaper', 'tuling'])
export type DesktopMode = z.infer<typeof desktopModeSchema>
export const desktopItemSchema = z.object({ kind: z.enum(['asset', 'event']), id: uuid }).strict()
export type DesktopItem = z.infer<typeof desktopItemSchema>
export const desktopPlaylistSchema = z.object({ id: uuid, name: z.string().trim().min(1).max(60), items: z.array(desktopItemSchema).max(200), order: z.enum(['sequence','shuffle']), intervalSeconds: z.number().int().min(5).max(86400), timing: z.enum(['duration','interval']) }).strict().refine(p => new Set(p.items.map(i => i.kind + ':' + i.id)).size === p.items.length, '列表不能重复添加同一内容')
export type DesktopPlaylist = z.infer<typeof desktopPlaylistSchema>
export const desktopProfileSchema = z.object({ settings: settingsSchema, playlists: z.array(desktopPlaylistSchema).min(1).max(30), selectedPlaylistId: uuid, current: desktopItemSchema.nullable(), autoPlay: z.boolean() }).strict().refine(p => new Set(p.playlists.map(l=>l.id)).size===p.playlists.length && p.playlists.some(l=>l.id===p.selectedPlaylistId), '播放列表不存在或重复')
export const interactionPositionSchema = z.object({displayId:z.string().min(1).max(100),x:z.number().min(0).max(1),y:z.number().min(0).max(1)}).strict()
export const interactionWidgetSchema = z.object({enabled:z.boolean(),position:interactionPositionSchema.nullable()}).strict()
export const desktopStateSchema = z.object({ version: z.literal(1), catalogVersion: z.number().int().min(0).max(1).default(0), activeMode: desktopModeSchema.nullable(), interactionWidget:interactionWidgetSchema.default({enabled:true,position:null}), favoriteOutfitIds: z.array(z.string().min(1).max(80)).max(2000).default([]), /** Outfits the user added: a name and a picture from the asset library, for one character (default 图零零). */ customOutfits: z.array(z.object({ id: z.string().regex(/^custom-[a-f0-9-]{36}$/), name: z.string().trim().min(1).max(30), assetId: uuid, characterId: z.string().max(60).default('tuling') }).strict()).max(200).default([]), selectedOutfitId: z.string().min(1).max(80).default('shirt-v1'), outfitAssignments: z.array(z.object({item:desktopItemSchema,outfitId:z.string().min(1).max(80).nullable()}).strict()).max(2000).default([]), characterAssetIds: z.array(uuid).max(1000), profiles: z.object({ wallpaper: desktopProfileSchema, tuling: desktopProfileSchema }).strict() }).strict()
export type DesktopState = z.infer<typeof desktopStateSchema>
export const defaultSettings: Settings = { wallpaperId: null, wallpaperLayout: 'single', wallpaperFit: 'cover', wallpaperDisplayId: null, wallpaperAssignments: [], paused: false, volume: 0, rotationIds: [], rotationMinutes: 0, reduceMotion: false }
export const desktopPlacementSchema = z.object({ wallpaperLayout:wallpaperLayoutSchema,wallpaperFit:wallpaperFitSchema,wallpaperDisplayId:z.string().min(1).max(100),wallpaperAssignments:z.array(wallpaperAssignmentSchema).max(32) }).strict().refine(p=>new Set(p.wallpaperAssignments.map(a=>a.displayId)).size===p.wallpaperAssignments.length,'同一屏幕只能分配一张壁纸')
export type DesktopPlacement = z.infer<typeof desktopPlacementSchema>
export type WallpaperLayout = z.infer<typeof wallpaperLayoutSchema>
export type WallpaperFit = z.infer<typeof wallpaperFitSchema>
export type WallpaperDisplay = { id: string; index: number; name: string; primary: boolean; bounds: { x: number; y: number; width: number; height: number }; physicalBounds?: { x: number; y: number; width: number; height: number }; scaleFactor: number }
export type EventState = { phase: 'idle' | 'preparing' | 'running' | 'restoring' | 'failed'; kind?:'music'|'rps'; name?: string; revisionId?: string; durationMs?: number; currentMs?: number; error?: string; outcome?: string }
export type MusicFrame = {sequence:number;rms:number;bass:number;peak:number;external:boolean;song:string;artist:string;source:string;mediaMusic:boolean}
export type MusicPresentation = {outfitName:string;targets:{x:number;y:number;width:number;height:number}[];reduceMotion:boolean}
export type MusicPulse = {sequence:number;level:number;strength:number;playing:boolean}
export type MusicState = {phase:'idle'|'preparing'|'playing'|'waiting'|'stopping'|'failed';monitor:'starting'|'ready'|'unavailable'|'disabled';enabled:boolean;outfitId:string|null;outfitName:string;assetId:string|null;available:boolean;invitation:boolean;song:string;artist:string;source:string;error?:string;assignments:{outfitId:string;assetId:string}[]}
export type DesktopInteractionState = {outfitId:string|null;outfitName:string;items:{eventId:string;name:string;durationMs:number;thumbnail:string;available:boolean}[];/** The applied outfit's daily (idle) videos, for the orb's 待机 tab. */dailies:{assetId:string;name:string;durationMs:number;thumbnail:string;current:boolean}[];phase:EventState['phase'];eventName:string;widget:DesktopState['interactionWidget'];music?:MusicState;rps?:RpsState}
export const interactionUiSchema = z.discriminatedUnion('type',[
  z.object({type:z.literal('panel'),open:z.boolean(),tab:z.enum(['chat','interactions','idle']).optional()}).strict(),
  z.object({type:z.enum(['drag-start','drag-update','drag-end','open-app'])}).strict()
])
export type InteractionUi = z.infer<typeof interactionUiSchema>
export type InteractionWindowLayout = {tab?:'chat'|'interactions'|'idle';prompt?:boolean;panelOpen?:boolean;width:number;height:number;ball:{x:number;y:number};menu:{x:number;y:number;width:number;height:number}|null}
export type Health = { id: 'native' | 'lively' | 'builtin-events' | 'desktop-playlist'; label: string; status: 'ready' | 'missing' | 'error'; detail: string }
const canvasPositionSchema = z.object({ x: z.number().finite().min(-50000).max(50000), y: z.number().finite().min(-50000).max(50000) }).strict()
/** The local engine goes up to 1024p. */
export const generationResolutionSchema = z.enum(['512p', '768p', '1024p'])
/** Picture aspect ratios of the generation templates (local picture model). */
export const imageGenerateAspects = ['1:1', '4:3', '3:4', '16:9', '9:16', '21:9'] as const
/** Picture sizes of the generation templates (local picture model). */
export const imageResolutionSchema = z.enum(['1K', '1.5K', '2K', '4K'])
export const imageResolutions = imageResolutionSchema.options
export type ImageResolution = z.infer<typeof imageResolutionSchema>
const generationNodeBase = { id: uuid, position: canvasPositionSchema, name: z.string().trim().max(120).optional(), resultJobId: uuid.optional() }
export const generationNodeSchema = z.discriminatedUnion('kind', [
  z.object({ ...generationNodeBase, kind: z.literal('prompt'), text: z.string().max(12000) }).strict(),
  // Legacy node roles remain readable; new input purposes belong to edges.
  z.object({ ...generationNodeBase, kind: z.literal('image-reference'), assetId: uuid.nullable(), role: z.enum(['reference', 'first-frame', 'last-frame']).optional() }).strict(),
  z.object({ ...generationNodeBase, kind: z.literal('video-reference'), assetId: uuid.nullable() }).strict(),
  z.object({ ...generationNodeBase, kind: z.literal('audio-reference'), assetId: uuid.nullable() }).strict(),
  z.object({ ...generationNodeBase, kind: z.literal('h3-generate'), prompt: z.string().max(12000).optional(), variant: z.enum(['fl2va', 'ref2va']), durationSeconds: z.number().int().min(4).max(15), aspectRatio: z.enum(['21:9', '16:9', '4:3', '1:1', '3:4', '9:16']), resolution: generationResolutionSchema.optional(), seed: z.number().int().min(0).max(2147483647) }).strict(),
  z.object({ ...generationNodeBase, kind: z.literal('output') }).strict()
])
export const generationEdgeSchema = z.object({ id: uuid, source: uuid, target: uuid, role: z.enum(['reference', 'first-frame', 'last-frame']).optional() }).strict()
export const generationProjectSchema = z.object({
  id: uuid,
  name: z.string().trim().max(120),
  nodes: z.array(generationNodeSchema).max(64),
  edges: z.array(generationEdgeSchema).max(128),
  viewport: z.object({ x: z.number().finite(), y: z.number().finite(), zoom: z.number().finite().min(0.2).max(2) }).strict()
}).strict().superRefine((project, ctx) => {
  const nodeIds = new Set(project.nodes.map(node => node.id))
  if (nodeIds.size !== project.nodes.length) ctx.addIssue({ code: 'custom', message: '画布节点 ID 重复' })
  if (new Set(project.edges.map(edge => edge.id)).size !== project.edges.length) ctx.addIssue({ code: 'custom', message: '画布连线 ID 重复' })
  for (const edge of project.edges) if (!nodeIds.has(edge.source) || !nodeIds.has(edge.target) || edge.source === edge.target) ctx.addIssue({ code: 'custom', message: '画布连线引用了无效节点' })
})
export type GenerationNode = z.infer<typeof generationNodeSchema>
export type GenerationEdge = z.infer<typeof generationEdgeSchema>
export type GenerationProject = z.infer<typeof generationProjectSchema>
export type GenerationProjectRecord = { project: GenerationProject; updatedAt: string }
export const h3InputSchema = z.object({
  projectId: uuid, nodeId: uuid, prompt: z.string().max(800000), variant: z.enum(['fl2va', 'ref2va']),
  durationSeconds: z.number().int().min(4).max(15), aspectRatio: z.enum(['21:9', '16:9', '4:3', '1:1', '3:4', '9:16']), resolution: generationResolutionSchema.optional(), seed: z.number().int().min(0).max(2147483647),
  references: z.array(z.object({ kind: z.enum(['image', 'video', 'audio']), assetId: uuid, role: z.enum(['reference', 'first-frame', 'last-frame']).optional() }).strict()).max(12)
}).strict()
export const generationInputSchema = h3InputSchema
export type H3InputSnapshot = z.infer<typeof h3InputSchema>
export type GenerationInputSnapshot = z.infer<typeof generationInputSchema>
export const generationJobSchema = z.object({
  id: uuid,
  projectId: uuid,
  nodeId: uuid,
  state: z.enum(['queued', 'preparing', 'running', 'cancelling', 'succeeded', 'cancelled', 'failed']),
  progress: z.number().min(0).max(1),
  stage: z.string().max(200),
  createdAt: z.string().datetime(),
  updatedAt: z.string().datetime(),
  outputAssetId: uuid.optional(),
  error: z.string().max(2000).optional(),
  input: generationInputSchema.optional(),
  preparation: z.object({ version: z.string().max(80), model: z.string().max(120), digest: z.string().max(80), prompt: z.string().max(40000), key: z.string().length(64), cached: z.boolean(), durationMs: z.number().nonnegative() }).strict().optional(),
  package: z.object({ id: z.string().max(120), version: z.string().max(120) }).strict().optional()
}).strict()
export type GenerationJob = z.infer<typeof generationJobSchema>
export type GenerationAttention = { jobId: string; detectedAt: string; lastActivityAt: string; stage: string; reason: 'no-progress' | 'status-unavailable' }
export type LocalAIStatus = { model: string; state: 'missing' | 'installing' | 'loading' | 'running' | 'ready' | 'error'; stage: string; progress: number; completedBytes: number; totalBytes: number; error?: string; download?: {phase:'connecting'|'downloading'|'retrying'|'verifying'|'moving';file:string;source:string;attempt:number;completedBytes:number;totalBytes:number;bytesPerSecond:number}; stopping?:boolean }
export type GenerationPackageInfo = { id: string; name: string; version: string; model: string; variants: ('fl2va' | 'ref2va')[]; active: boolean }
export type H3ModelProfileStatus = { id: string; name: string; variant: 'fl2va' | 'ref2va'; ready: boolean; installedBytes: number; totalBytes: number }
export type H3SetupStatus = {
  state: 'missing' | 'partial' | 'installing' | 'ready' | 'failed' | 'cancelled'
  stage: string
  progress: number
  completedBytes: number
  totalBytes: number
  engineReady: boolean
  engineName: string
  licenseAccepted: boolean
  licenseName: string
  activeProfileId?: string
  profiles: H3ModelProfileStatus[]
  error?: string
}
export type H3RuntimeStatus = { status: 'missing' | 'stopped' | 'ready' | 'busy' | 'error'; label: string; detail: string; endpoint: string; activePackageId?: string; packages: GenerationPackageInfo[]; setup?: H3SetupStatus }
export type Snapshot = { characters?: CharactersState; rps?:RpsState; music?: MusicState; desktop: DesktopState; assets: Asset[]; drafts: DraftRecord[]; published: PublishedEvent[]; settings: Settings; displays: WallpaperDisplay[]; event: EventState; eventPackage?: EventPackageState; health: Health[]; wallpaperStatus: string; apiPort: number | null; generationProjects: GenerationProjectRecord[]; generationJobs: GenerationJob[]; generationAttention?: GenerationAttention; h3Runtime: H3RuntimeStatus; localAI?: LocalAIStatus; localAIModels?: LocalAIStatus[] }
const settingsPatchSchema = z.object({
  wallpaperLayout: wallpaperLayoutSchema.optional(),
  wallpaperFit: wallpaperFitSchema.optional(),
  wallpaperDisplayId: z.string().min(1).max(100).nullable().optional(),
  wallpaperAssignments: z.array(wallpaperAssignmentSchema).max(32).optional(),
  paused: z.boolean().optional(),
  volume: z.number().int().min(0).max(100).optional(),
  rotationIds: z.array(uuid).max(100).optional(),
  rotationMinutes: z.number().min(0).max(1440).optional(),
  reduceMotion: z.boolean().optional()
}).strict()
export const mediaEditSchema = z.object({ id: uuid, assetId: uuid, operation: z.enum(['frame', 'crop', 'trim']), startMs: z.number().int().min(0), endMs: z.number().int().positive().optional(), region: regionSchema.optional() }).strict()
export type MediaEdit = z.infer<typeof mediaEditSchema>
export const commandSchema = z.discriminatedUnion('type', [
  ...assistantCommands,
  ...rpsCommands,
  z.object({ type: z.literal('snapshot') }).strict(),
  z.object({ type: z.literal('desktop.layout') }).strict(),
  z.object({type:z.literal('music.status')}).strict(),
  z.object({type:z.literal('music.start'),outfitId:z.string().min(1).max(80)}).strict(),
  z.object({type:z.literal('music.stop')}).strict(),
  z.object({type:z.literal('music.dismiss')}).strict(),
  z.object({type:z.literal('music.settings'),enabled:z.boolean()}).strict(),
  z.object({type:z.literal('music.assign'),outfitId:z.string().min(1).max(80),assetId:uuid.nullable()}).strict(),
  z.object({type:z.literal('desktop.interaction.status')}).strict(),
  z.object({type:z.literal('desktop.interaction.trigger'),outfitId:z.string().min(1).max(80),eventId:uuid}).strict(),
  /** The orb's 待机 tab: play one of the applied outfit's own daily videos now. */
  z.object({type:z.literal('desktop.interaction.idle'),outfitId:z.string().min(1).max(80),assetId:uuid}).strict(),
  z.object({type:z.literal('desktop.interaction.widget'),patch:z.object({enabled:z.boolean().optional(),position:interactionPositionSchema.nullable().optional()}).strict().refine(p=>p.enabled!==undefined||p.position!==undefined,'请指定开关或位置')}).strict(),
  z.object({ type: z.literal('desktop.configure'),mode:desktopModeSchema,assetId:uuid,placement:desktopPlacementSchema }).strict(),
  /** paths: files dropped on the window (the main window only; the HTTP API refuses this command); none = a file dialog. */
  z.object({ type: z.literal('assets.import'), purpose: z.enum(['wallpaper', 'generation']).optional(), paths: z.array(z.string().min(3).max(1024)).max(50).optional() }).strict(),
  z.object({ type: z.literal('assets.derive'), edit: mediaEditSchema }).strict(),
  z.object({ type: z.literal('assets.derive.cancel'), id: uuid }).strict(),
  /** Where an asset is used (shown before deleting), and deleting one of the user's own assets. */
  z.object({ type: z.literal('assets.usage'), id: uuid }).strict(),
  z.object({ type: z.literal('assets.delete'), id: uuid }).strict(),
  z.object({ type: z.literal('desktop.play'), mode: desktopModeSchema, item: desktopItemSchema.optional(), autoPlay: z.boolean().optional() }).strict(),
  z.object({ type: z.literal('desktop.stop') }).strict(),
  z.object({ type: z.literal('desktop.next'), mode: desktopModeSchema, direction: z.enum(['next','previous']) }).strict(),
  z.object({ type: z.literal('desktop.settings'), mode: desktopModeSchema, patch: settingsPatchSchema }).strict(),
  z.object({ type: z.literal('desktop.playlist.save'), mode: desktopModeSchema, playlist: desktopPlaylistSchema }).strict(),
  z.object({ type: z.literal('desktop.playlist.select'), mode: desktopModeSchema, id: uuid }).strict(),
  z.object({ type: z.literal('desktop.playlist.delete'), mode: desktopModeSchema, id: uuid }).strict(),
  z.object({ type: z.literal('desktop.autoplay'), mode: desktopModeSchema, enabled: z.boolean() }).strict(),
  z.object({ type: z.literal('desktop.library.add'), assetIds: z.array(uuid).min(1).max(100), outfitId:z.string().min(1).max(80).optional() }).strict(),
  z.object({type:z.literal('desktop.outfit.favorite'),outfitId:z.string().min(1).max(80),favorite:z.boolean()}).strict(),
  /** Add your own outfit (a picture from the library) or change / remove one you added. */
  z.object({type:z.literal('desktop.outfit.custom.save'),outfitId:z.string().regex(/^custom-[a-f0-9-]{36}$/).optional(),name:z.string().trim().min(1).max(30),assetId:uuid,/** Whose outfit it is (default 图零零). */characterId:z.string().max(60).optional()}).strict(),
  z.object({type:z.literal('desktop.outfit.custom.remove'),outfitId:z.string().regex(/^custom-[a-f0-9-]{36}$/)}).strict(),
  z.object({type:z.literal('desktop.outfit.select'),outfitId:z.string().min(1).max(80)}).strict(),
  z.object({type:z.literal('desktop.outfit.apply'),outfitId:z.string().min(1).max(80),target:z.discriminatedUnion('scope',[
    z.object({scope:z.literal('single'),displayId:z.string().min(1).max(100)}).strict(),
    z.object({scope:z.literal('duplicate')}).strict()
  ])}).strict(),
  z.object({type:z.literal('desktop.outfit.assign'),item:desktopItemSchema,outfitId:z.string().min(1).max(80).nullable()}).strict(),
  z.object({ type: z.literal('wallpaper.apply'), assetId: uuid, displayId: z.string().min(1).max(100).optional(), scope: z.enum(['display', 'duplicate', 'span']).optional(), fit: wallpaperFitSchema.optional() }).strict(),
  z.object({ type: z.literal('wallpaper.stop') }).strict(),
  z.object({ type: z.literal('wallpaper.settings'), patch: settingsPatchSchema }).strict(),
  z.object({ type: z.literal('draft.save'), spec: draftSchema }).strict(),
  z.object({ type: z.literal('draft.delete'), id: uuid }).strict(),
  z.object({ type: z.literal('event.package.export'), source: z.enum(['draft', 'published']), id: uuid }).strict(),
  z.object({ type: z.literal('event.package.import') }).strict(),
  z.object({ type: z.literal('event.package.cancel') }).strict(),
  z.object({ type: z.literal('event.publish'), spec: eventSpecSchema }).strict(),
  z.object({ type: z.literal('event.trigger'), revisionId: uuid, revealDesktop: z.boolean().optional() }).strict(),
  z.object({ type: z.literal('event.cancel') }).strict(),
  z.object({ type: z.literal('generation.project.save'), project: generationProjectSchema }).strict(),
  z.object({ type: z.literal('generation.project.delete'), id: uuid }).strict(),
  z.object({ type: z.literal('generation.runtime.probe') }).strict(),
  z.object({ type: z.literal('generation.setup.install'), profileId: z.string().regex(/^[a-z0-9][a-z0-9._-]{0,79}$/i), acceptedLicense: z.literal(true) }).strict(),
  z.object({ type: z.literal('generation.setup.cancel') }).strict(),
  z.object({ type: z.literal('generation.license.open') }).strict(),
  z.object({ type: z.literal('generation.package.activate'), packageId: z.string().regex(/^[a-z0-9][a-z0-9._-]{0,79}$/i) }).strict(),
  z.object({ type: z.literal('generation.start'), project: generationProjectSchema, nodeId: uuid }).strict(),
  z.object({ type: z.literal('generation.cancel'), jobId: uuid }).strict(),
  z.object({ type: z.literal('generation.continue-waiting'), jobId: uuid, detectedAt: z.string().datetime() }).strict(),
  z.object({ type: z.literal('ai.runtime.probe'), modelId: z.enum(['managed-qwen', 'managed-flash-next', 'managed-qwen-iq4']).optional() }).strict(),
  z.object({ type: z.literal('ai.setup.install'), modelId: z.enum(['managed-qwen', 'managed-flash-next', 'managed-qwen-iq4']).optional() }).strict(),
  z.object({ type: z.literal('ai.setup.cancel'), modelId: z.enum(['managed-qwen', 'managed-flash-next', 'managed-qwen-iq4']).optional() }).strict(),
  z.object({ type: z.literal('app.open-data') }).strict(),
  z.object({ type: z.literal('app.copy-diagnostics') }).strict(),
  z.object({ type: z.literal('app.open-logs') }).strict(),
  ...characterCommandSchema.options
])
export type Command = z.infer<typeof commandSchema>
export type Reply = { ok: true; data?: unknown } | { ok: false; error: string; code: string }
export type AppEvent = {type:'appearance';preference:'system'|'light'|'dark'} | {type:'tuling';state:import('./tuling.ts').TulingState} | {type:'companion';state:import('./companion.ts').CompanionState} | {type:'rps-state';state:RpsState} | {type:'music-pulse';pulse:MusicPulse} | {type:'interaction-window';layout:InteractionWindowLayout} | {type:'interaction';state:DesktopInteractionState} | {type:'browser';tabs:import('./browser.ts').BrowserStatus[]} | { type: 'snapshot'; snapshot: Snapshot } | { type: 'notice'; message: string } | { type: 'assistant'; update: AssistantUpdate }
const boundsSchema = z.object({ x: z.number().int(), y: z.number().int(), width: z.number().int().positive().max(32768), height: z.number().int().positive().max(32768) })
const displaySchema = z.object({ bounds: boundsSchema, workArea: boundsSchema, primary: z.boolean() }).strict()
export const desktopLayoutSchema = z.object({ taskbars: z.array(z.object({ bounds: boundsSchema, image: z.string().max(4000000).startsWith('data:image/png;base64,') }).strict()).max(128).optional(), bounds: boundsSchema, primary: boundsSchema, displays: z.array(displaySchema).max(32).default([]), iconsVisible: z.boolean(), icons: z.array(z.object({ id: z.string().max(100), name: z.string().max(1024), x: z.number(), y: z.number(), width: z.number().positive().max(2048), height: z.number().positive().max(2048), imageSize: z.number().positive().max(512), image: z.string().max(400000).startsWith('data:image/png;base64,') })).max(512) })
export type DesktopLayout = z.infer<typeof desktopLayoutSchema>
export type DesktopIcon = DesktopLayout['icons'][number]
export type SurfacePayload = {kind:'rps-controls';state:RpsState} | {kind:'rps-game';game:RpsPresentation} | {kind:'desktop-loading'} | {kind:'interaction-launcher';state:DesktopInteractionState;panelOnly?:boolean} | { kind: 'overlay'; volume?:number; spec: EventDraft; asset: Asset; assets?: Asset[]; desktop?: DesktopLayout; music?:MusicPresentation } | { kind: 'probe'; assetId: string; url: string; mediaKind: 'video' | 'audio' } | { kind: 'media-edit'; asset: Asset; edit: MediaEdit } | { kind: 'main' }
export interface DesktopApi {
  /** The local path of a file dropped on the page (model files dragged into 设置 → 模型). */
  filePath(file: File): string
  companion(command:import('./companion.ts').CompanionCommand):Promise<import('./companion.ts').CompanionReply>
  tuling(command:import('./tuling.ts').TulingCommand):Promise<import('./tuling.ts').TulingReply>
  /** Main window only. appearance also reaches the desktop host's windows (docs/contracts/desktop-host-v1.md). */
  windowChrome(palette: { background: string; foreground: string; height?: number; appearance?: 'system' | 'light' | 'dark' }): void
  interactionUi(action:InteractionUi):Promise<Reply>
  request(command: Command): Promise<Reply>
  subscribe(handler: (event: AppEvent) => void): () => void
  surface(): Promise<SurfacePayload>
  media(message: { type: 'ready' | 'progress' | 'waiting' | 'ended' | 'error' | 'probe' | 'derived'; waiting?: boolean; currentMs?: number; error?: string; width?: number; height?: number; durationMs?: number; thumbnail?: string; bytes?: Uint8Array }): void
  onPlay(handler: () => void): () => void
}
