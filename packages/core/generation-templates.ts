import { z } from 'zod'
import bundled from '../../config/generation-templates.json' with { type: 'json' }
import { generationResolutionSchema, imageGenerateAspects, imageResolutionSchema } from '../contracts/index.ts'

/**
 * R027 生成模板 (docs 方案 4.4; user 11-21: 「生成的东西，能和我们示例图零零的那种一样，这样就统一了」): every AI picture and
 * video of a character follows a fixed template — style, framing, camera, light, background, ratio, size, length —
 * and the user only fills its blanks ({name}, {appearance}, {outfit}). Style A: 写实 by default; 保持二次元 swaps only
 * the style sentence. The templates ship with the app in config/generation-templates.json (versioned).
 */
const style = z.object({ realistic: z.string().max(400), anime: z.string().max(400) }).strict()
const common = { label: z.string().min(1).max(20), base: z.string().min(10).max(2000), reference: z.string().max(600).optional(), style }
export const imageTemplateSchema = z.object({
  ...common, kind: z.literal('image'), model: z.string().regex(/^[A-Za-z0-9._-]{1,80}$/), aspectRatio: z.enum(imageGenerateAspects), resolution: imageResolutionSchema,
  background: z.enum(['auto', 'transparent']).optional(),
}).strict()
export const videoTemplateSchema = z.object({
  ...common, kind: z.literal('video'), variant: z.enum(['fl2va', 'ref2va']), durationSeconds: z.number().int().min(4).max(15),
  aspectRatio: z.enum(['21:9', '16:9', '4:3', '1:1', '3:4', '9:16']), resolution: generationResolutionSchema,
}).strict()
export const generationTemplatesSchema = z.object({
  version: z.number().int().positive(), note: z.string().max(1000).optional(),
  templates: z.object({ turnaround: imageTemplateSchema, cover: imageTemplateSchema, avatar: imageTemplateSchema, outfit: imageTemplateSchema, chatFrame: imageTemplateSchema, scene: imageTemplateSchema, idle: videoTemplateSchema, daily: videoTemplateSchema }).strict(),
}).strict()
export type GenerationTemplates = z.infer<typeof generationTemplatesSchema>
export type ImageTemplateKind = 'turnaround' | 'cover' | 'avatar' | 'outfit' | 'chatFrame' | 'scene'
export type VideoTemplateKind = 'idle' | 'daily'
export type ImageTemplate = z.infer<typeof imageTemplateSchema>

export const generationTemplates: GenerationTemplates = generationTemplatesSchema.parse(bundled)

export type TemplateInput = { name: string; appearance?: string; outfit?: string; scene?: string; action?: string; anime?: boolean; withReference?: boolean }
const sentence = (text?: string) => { const t = (text ?? '').trim().replace(/\s+/g, ' '); return t && !/[。！？.!?]$/.test(t) ? t + '。' : t }

/** The template's text with the user's blanks filled in (they never change the template itself). */
export function fillTemplate(t: Pick<ImageTemplate, 'base' | 'reference' | 'style'>, input: TemplateInput) {
  const values: Record<string, string> = {
    name: input.name.trim() || '角色',
    appearance: input.appearance?.trim() ? `外观：${sentence(input.appearance.slice(0, 1000))}` : '',
    outfit: sentence(input.outfit?.slice(0, 600)),
    scene: sentence(input.scene?.slice(0, 300)) || '一个明亮温馨的房间。',
    action: sentence(input.action?.slice(0, 300)),
    reference: input.withReference && t.reference ? t.reference : '',
    style: input.anime ? t.style.anime : t.style.realistic,
  }
  return t.base.replace(/\{(name|appearance|outfit|scene|action|reference|style)\}/g, (_, key: string) => values[key]).replace(/\s{2,}/g, ' ').trim()
}

/** A video prompt from a template (a 聊天形象 idle loop, a 桌面日常 clip) with its fixed length, ratio and size. */
export function videoRequest(kind: VideoTemplateKind, input: TemplateInput, templates = generationTemplates) {
  const t = templates.templates[kind]
  return { prompt: fillTemplate(t, input), variant: t.variant, durationSeconds: t.durationSeconds, aspectRatio: t.aspectRatio, resolution: t.resolution }
}

/** One picture from a template: what to send to the local picture model (model is kept for templates shared with other builds). */
export function imageRequest(kind: ImageTemplateKind, input: TemplateInput & { model?: string }, templates = generationTemplates) {
  const t = templates.templates[kind]
  return { prompt: fillTemplate(t, input), model: input.model ?? t.model, aspectRatio: t.aspectRatio, resolution: t.resolution, ...(t.background === 'transparent' ? { background: 'transparent' as const } : {}) }
}
