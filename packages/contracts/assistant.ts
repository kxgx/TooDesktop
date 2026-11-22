import { z } from 'zod'
import { browserBounds, browserAction, browserTools, type BrowserPage } from './browser.ts'
import { MAX_MODEL_OUTPUT } from './model-budget.ts'
import { piCommands, piOperation, piTools } from './pi.ts'
import { modelCommands, type ModelChoice, type ModelProfile } from './models.ts'
import { workspaceCommands, type AssistantWorkspaceInfo, type WorkspaceBinding, type WorkspaceEntry } from './workspaces.ts'
import type { Asset, GenerationJob, Settings, WallpaperDisplay, WallpaperFit } from './index.ts'

export const assistantActionSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('wallpaper'), assetId: z.string().uuid(), displayId: z.string().min(1).max(100), scope: z.enum(['display', 'duplicate', 'span']), fit: z.enum(['cover', 'contain', 'stretch', 'center']) }).strict(),
  z.object({ kind: z.literal('refresh-desktop') }).strict()
])
export type AssistantAction = z.infer<typeof assistantActionSchema>

export const assistantTools = [...piTools, ...browserTools, 'extension', 'games_list', 'game_launch', 'play_action', 'desktop_status', 'assets_search', 'wallpaper_apply', 'generation_status', 'files_list', 'file_read', 'file_write', 'ask_user', 'task_plan', 'workspace_list', 'workspace_search', 'workspace_read', 'workspace_write', 'workspace_edit'] as const
export const assistantToolSchema = z.enum(assistantTools)
export type AssistantToolName = z.infer<typeof assistantToolSchema>
export const assistantCommands = [
  z.object({type:z.literal('assistant.browser.hide'),sessionId:z.string().uuid()}).strict(),
  z.object({type:z.literal('assistant.browser.status')}).strict(),
  z.object({type:z.literal('assistant.browser.layout'),sessionId:z.string().uuid().optional(),bounds:browserBounds.optional()}).strict(),
  z.object({type:z.literal('assistant.browser.navigate'),sessionId:z.string().uuid(),url:z.string().url().max(2000)}).strict(),
  z.object({type:z.literal('assistant.browser.action'),sessionId:z.string().uuid(),action:browserAction}).strict(),
  z.object({ type: z.literal('assistant.browser.show'), sessionId: z.string().uuid() }).strict(),
  ...modelCommands,
  ...piCommands,
  ...workspaceCommands,
  z.object({ type: z.literal('assistant.act'), sessionId: z.string().uuid(), requestId: z.string().uuid(), sourceStepId: z.string().min(1).max(260), action: assistantActionSchema }).strict(),
  z.object({ type: z.literal('assistant.list') }).strict(),
  z.object({ type: z.literal('assistant.retry'), sessionId: z.string().uuid(), taskId: z.string().uuid(), requestId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.create'), workspaceId: z.string().uuid().optional() }).strict(),
  z.object({ type: z.literal('assistant.open'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.rename'), sessionId: z.string().uuid(), title: z.string().trim().min(1).max(80) }).strict(),
  z.object({ type: z.literal('assistant.archive'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.submit'), sessionId: z.string().uuid(), requestId: z.string().uuid(), text: z.string().trim().min(1).max(12000), tools: z.array(assistantToolSchema).max(64), desktopReference: z.boolean().default(false), attachments: z.array(z.string().uuid()).max(12).optional(), operation: piOperation.optional(), mode: z.enum(['now', 'queue', 'steer']).optional(), modelId: z.string().min(1).max(80).optional(), modelRevision: z.number().int().positive().optional() }).strict(),
  z.object({ type: z.literal('assistant.import'), sessionId: z.string().uuid(), name: z.string().min(1).max(180), base64: z.string().min(1).max(14000000) }).strict(),
  z.object({ type: z.literal('assistant.files'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.file'), sessionId: z.string().uuid(), fileId: z.string().uuid(), action: z.enum(['preview', 'reveal', 'run']), page: z.number().int().min(1).max(200).optional(), offset: z.number().int().min(0).max(300000).optional() }).strict(),
  z.object({ type: z.literal('assistant.folder'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.answer'), sessionId: z.string().uuid(), questionId: z.string().uuid(), text: z.string().trim().min(1).max(4000), requestId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.queue'), id: z.string().uuid(), action: z.enum(['remove', 'resume', 'edit', 'up']), text: z.string().trim().min(1).max(12000).optional() }).strict(),
  z.object({ type: z.literal('assistant.search'), query: z.string().trim().min(1).max(200) }).strict(),
  z.object({ type: z.literal('assistant.fork'), sessionId: z.string().uuid(), messageId: z.string().min(1).max(200) }).strict(),
  z.object({ type: z.literal('assistant.cancel'), taskId: z.string().uuid() }).strict()
] as const
export type AssistantPhase = 'preparing' | 'waiting-resource' | 'waiting-user' | 'streaming' | 'executing-tool' | 'compacting' | 'cancelling' | 'completed' | 'failed' | 'cancelled' | 'interrupted'
export type AssistantSession = { id: string; title: string; updatedAt: string; workspaceId?: string | null }
export type AssistantTask = { id: string; sessionId: string; phase: AssistantPhase; stage: string; createdAt: string; updatedAt: string; error?: string; origin?: 'user' | 'agent'; requestKey?: string; model?: ModelChoice; workspace?: WorkspaceBinding; tools?: AssistantToolName[]; retryOf?: string }
export type AssistantAsset = Pick<Asset, 'id' | 'name' | 'kind' | 'width' | 'height' | 'durationMs' | 'thumbnail'>
export type AssistantJob = Pick<GenerationJob, 'id' | 'projectId' | 'state' | 'progress' | 'stage' | 'updatedAt' | 'outputAssetId' | 'error'> & { name: string; durationSeconds?: number; resolution?: string }
export type AssistantFile = { id: string; sessionId: string; name: string; kind: 'input' | 'output'; bytes: number; pages: number; createdAt: string; revision: number; previousId?: string; image?: { width: number; height: number; mimeType: 'image/jpeg'; thumbnail: string } }
export type AssistantQuestion = { id: string; sessionId: string; taskId: string; stepId: string; question: string; options: string[]; state: 'pending' | 'answered' | 'cancelled'; answer?: string; tools: AssistantToolName[]; model?: ModelChoice }
export type AssistantQueue = { id: string; sessionId: string; text: string; paused: boolean }
export type AssistantPayload = BrowserPage
  | { kind: 'terminal'; command: string; output: string; exitCode?: number; tool?: string }
  | { kind: 'workspace'; workspaceId: string; path: string; entries?: WorkspaceEntry[]; truncated?: boolean; excerpt?: string; before?: string; after?: string; changed?: boolean }
  | { kind: 'desktop'; displays: (WallpaperDisplay & { wallpaper?: AssistantAsset })[]; layout: Settings['wallpaperLayout']; fit: WallpaperFit; paused: boolean; status: string }
  | { kind: 'assets'; query: string; total: number; assets: AssistantAsset[] }
  | { kind: 'wallpaper'; asset: AssistantAsset; displays: Pick<WallpaperDisplay, 'id' | 'name'>[]; scope: 'display' | 'duplicate' | 'span'; fit: WallpaperFit; status: string }
  | { kind: 'generation'; jobs: AssistantJob[] }
  | { kind: 'files'; files: AssistantFile[]; excerpt?: string }
  | { kind: 'question'; questionId: string; question: string; answer: string }
  | { kind: 'plan'; steps: { text: string; state: 'pending' | 'running' | 'completed' }[] }
export type AssistantResult = { text: string; assetId?: string; displayId?: string; version?: 1; capturedAt?: string; payload?: AssistantPayload; content?: ({ type: 'text'; text: string } | { type: 'image'; data: string; mimeType: string })[] }
export type AssistantStep = { id: string; taskId: string; sessionId: string; tool: AssistantToolName; state: 'running' | 'completed' | 'failed' | 'unknown'; label: string; result?: AssistantResult; origin?: 'user' | 'agent'; sourceStepId?: string; startedAt?: string; finishedAt?: string; inputSummary?: string }
export type AssistantMessage = { id: string; role: 'user' | 'assistant'; text: string; timestamp: number; taskId?: string; attachments?: string[] }
export type AssistantOverview = { sessions: AssistantSession[]; tasks: AssistantTask[]; ready: boolean; detail: string; queue?: AssistantQueue[]; models?: ModelProfile[]; workspaces?: AssistantWorkspaceInfo[] }
export type AssistantView = { sessionId: string; messages: AssistantMessage[]; steps: AssistantStep[]; files?: AssistantFile[]; questions?: AssistantQuestion[] }
export type AssistantUpdate = { sequence: number; overview: AssistantOverview; view?: AssistantView }

// Parent/child messages are versioned and bound to the active task. No paths or model endpoints.
export const aiToolCallSchema = z.object({ id: z.string().min(1).max(200), name: z.string().regex(/^[a-zA-Z0-9_]{1,80}$/), arguments: z.record(z.string(), z.unknown()) }).strict()
export const aiImageSchema = z.object({ data: z.string().min(1).max(2800000).regex(/^[A-Za-z0-9+/]+={0,2}$/), mimeType: z.enum(['image/jpeg', 'image/png', 'image/webp']) }).strict()
export type AIImage = z.infer<typeof aiImageSchema>
export const aiChatMessageSchema = z.object({ role: z.enum(['system', 'user', 'assistant', 'tool']), content: z.string().max(2000000), images: z.array(aiImageSchema).max(6).optional(), toolCalls: z.array(aiToolCallSchema).max(16).optional(), toolName: z.string().max(80).optional(), toolCallId: z.string().max(200).optional() }).strict()
export const aiChatRequestSchema = z.object({ messages: z.array(aiChatMessageSchema).max(2048), tools: z.array(z.object({ name: z.string().regex(/^[a-zA-Z0-9_]{1,80}$/), description: z.string().max(4000), parameters: z.record(z.string(), z.unknown()) }).strict()).max(128), maxTokens: z.number().int().min(1).max(MAX_MODEL_OUTPUT) }).strict()
export type AIChatRequest = z.infer<typeof aiChatRequestSchema>
export type AIChatResult = { text: string; calls: z.infer<typeof aiToolCallSchema>[]; inputTokens: number; outputTokens: number; stopReason?: 'length' }
export const hostMessageSchema = z.object({ v: z.literal(1), id: z.string().uuid(), taskId: z.string().uuid().optional(), sessionId: z.string().uuid().optional(), type: z.enum(['ready', 'reply', 'model', 'model-cancel', 'tool', 'tool-error', 'extension-event', 'extension-ui', 'text', 'user', 'phase']), data: z.unknown().optional(), error: z.string().max(2000).optional() }).strict()
export type HostMessage = z.infer<typeof hostMessageSchema>
