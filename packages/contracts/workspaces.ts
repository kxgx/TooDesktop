import { z } from 'zod'

export type AssistantWorkspaceInfo = { id: string; name: string; storage: 'managed' | 'linked'; directory: string; instructions: string; writable: boolean; archived: boolean; revision: number }
/** Captured by the main process, never accepted from a renderer or model. */
export type WorkspaceBinding = AssistantWorkspaceInfo & { root: string }
export type WorkspaceEntry = { path: string; directory: boolean; bytes?: number; line?: number; excerpt?: string }
export type WorkspaceListing = { workspaceId: string; path: string; entries: WorkspaceEntry[]; truncated: boolean }
export type WorkspaceDocument = { workspaceId: string; path: string; text: string; version: string; offset: number; totalCharacters: number; nextOffset?: number }
const id = z.string().uuid(), path = z.string().max(500)
export const workspaceCommands = [
  z.object({ type: z.literal('assistant.workspace.create'), name: z.string().trim().min(1).max(60), storage: z.enum(['managed', 'linked']) }).strict(),
  z.object({ type: z.literal('assistant.workspace.update'), id, name: z.string().trim().min(1).max(60), instructions: z.string().max(8000), writable: z.boolean() }).strict(),
  z.object({ type: z.literal('assistant.workspace.archive'), id, archived: z.boolean() }).strict(),
  z.object({ type: z.literal('assistant.workspace.relink'), id }).strict(),
  z.object({ type: z.literal('assistant.workspace.assign'), sessionId: id, workspaceId: id.nullable() }).strict(),
  z.object({ type: z.literal('assistant.workspace.list'), id, path: path.default(''), query: z.string().max(200).optional(), content: z.boolean().default(false) }).strict(),
  z.object({ type: z.literal('assistant.workspace.read'), id, path, offset: z.number().int().min(0).default(0) }).strict(),
  z.object({ type: z.literal('assistant.workspace.folder'), id }).strict(),
  z.object({ type: z.literal('assistant.archived') }).strict(),
  z.object({ type: z.literal('assistant.restore'), sessionId: id }).strict()
] as const
