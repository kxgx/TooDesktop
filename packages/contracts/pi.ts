import { z } from 'zod'

export const piTools = ['read', 'write', 'edit', 'bash', 'powershell', 'grep', 'find', 'ls'] as const
export const piResourceKind = z.enum(['skills', 'prompts', 'extensions'])
export const piOperation = z.object({ kind: z.enum(['compact', 'shell', 'command']), text: z.string().max(12000), excludeFromContext: z.boolean().optional() }).strict()
export const piCommands = [
  z.object({ type: z.literal('assistant.pi.directory'), sessionId: z.string().uuid(), action: z.enum(['list','read','folder']), path: z.string().max(500).default(''), query: z.string().max(200).optional(), content: z.boolean().optional(), offset: z.number().int().min(0).max(1000000).optional() }).strict(),
  z.object({ type: z.literal('assistant.pi.info'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.pi.tree'), sessionId: z.string().uuid(), entryId: z.string().max(200) }).strict(),
  z.object({ type: z.literal('assistant.pi.clone'), sessionId: z.string().uuid() }).strict(),
  z.object({ type: z.literal('assistant.pi.export'), sessionId: z.string().uuid(), format: z.enum(['jsonl', 'html']) }).strict(),
  z.object({ type: z.literal('assistant.pi.import'), name: z.string().max(180), text: z.string().max(20000000) }).strict(),
  z.object({ type: z.literal('assistant.pi.resources') }).strict(),
  z.object({ type: z.literal('assistant.pi.resource.save'), kind: piResourceKind, name: z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/), text: z.string().max(200000), enabled: z.boolean() }).strict(),
  z.object({ type: z.literal('assistant.pi.resource.remove'), kind: piResourceKind, name: z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/) }).strict(),
  z.object({ type: z.literal('assistant.pi.package'), action: z.enum(['install', 'update', 'remove']), source: z.string().min(1).max(500) }).strict()
] as const
export type PiInfo = { entries: { id: string; parentId: string | null; type: string; role?: string; text: string; active: boolean }[]; inputTokens: number; outputTokens: number; cost: number; messages: number; leafId: string | null; sessionId: string }
export type PiResources = { items: { kind: z.infer<typeof piResourceKind>; name: string; text: string; enabled: boolean }[]; packages: { source: string; installed: boolean }[]; version: string }
