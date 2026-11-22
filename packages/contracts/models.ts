import { z } from 'zod'
import modelConfig from '../../config/models.json' with { type: 'json' }
import { MAX_MODEL_CONTEXT, MAX_MODEL_OUTPUT } from './model-budget.ts'
import type { LocalAIStatus } from './index.ts'

export const modelProfileSchema = z.object({
  id: z.string().uuid().optional(), revision: z.number().int().positive().optional(),
  name: z.string().trim().min(1).max(60), protocol: z.enum(['ollama', 'openai-compatible']),
  location: z.enum(['local', 'remote']), baseUrl: z.string().trim().url().max(500),
  model: z.string().trim().min(1).max(160), vision: z.boolean(), tools: z.boolean(),
  contextWindow: z.number().int().min(8192).max(MAX_MODEL_CONTEXT).default(131072),
  maxTokens: z.number().int().min(256).max(MAX_MODEL_OUTPUT).default(16384)
}).strict()
export type ModelProfileInput = z.infer<typeof modelProfileSchema>
export type ModelChoice = { id: string; revision: number; name: string; model: string; location: 'local' | 'remote'; vision: boolean; tools: boolean; contextWindow: number; maxTokens: number }
export type ModelProfile = ModelChoice & { protocol: 'managed' | 'ollama' | 'openai-compatible'; baseUrl: string; hasKey: boolean; status?: LocalAIStatus }
export const managedModel: ModelProfile = { id: 'managed-qwen', revision: 1, name: 'Qwen3.8 · 内置', model: modelConfig.language.model, location: 'local', vision: true, tools: true, contextWindow: modelConfig.language.contextLength, maxTokens: modelConfig.language.maxOutputTokens, protocol: 'managed', baseUrl: modelConfig.language.endpoint, hasKey: false }
export const flashNextModel: ModelProfile = { id: 'managed-flash-next', revision: 1, name: 'Qwen3.8 Flash-Next', model: modelConfig.flashNext.model, location: 'local', vision: true, tools: true, contextWindow: modelConfig.flashNext.contextLength, maxTokens: modelConfig.flashNext.maxOutputTokens, protocol: 'managed', baseUrl: modelConfig.flashNext.endpoint, hasKey: false }
export const qwenIq4Model: ModelProfile = { id: 'managed-qwen-iq4', revision: 1, name: 'Qwen3.8 27B · IQ4', model: modelConfig.qwenIq4.model, location: 'local', vision: true, tools: true, contextWindow: modelConfig.qwenIq4.contextLength, maxTokens: modelConfig.qwenIq4.maxOutputTokens, protocol: 'managed', baseUrl: modelConfig.qwenIq4.endpoint, hasKey: false }
export const managedModels = [managedModel, flashNextModel, qwenIq4Model]
export type ManagedModelId = 'managed-qwen' | 'managed-flash-next' | 'managed-qwen-iq4'
export const modelChoiceSchema = z.object({ id: z.string().min(1).max(80), revision: z.number().int().positive(), name: z.string().max(60), model: z.string().max(160), location: z.enum(['local', 'remote']), vision: z.boolean(), tools: z.boolean(), contextWindow: z.number().int().min(8192).max(MAX_MODEL_CONTEXT), maxTokens: z.number().int().min(256).max(MAX_MODEL_OUTPUT) }).strict()
export const modelCommands = [
  z.object({ type: z.literal('assistant.models') }).strict(),
  z.object({ type: z.literal('assistant.model.save'), profile: modelProfileSchema, apiKey: z.string().max(2000).optional() }).strict(),
  z.object({ type: z.literal('assistant.model.remove'), id: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.model.test'), id: z.string().min(1).max(80) }).strict()
] as const
