import { z } from 'zod'

export const browserTools = ['browser_open', 'browser_read', 'browser_action'] as const
export type BrowserOpen = { url: string } | { path: string } | { fileId: string }
// Some local chat templates only render top-level properties, hiding union branches.
// Expose every target field there; enforce exactly one target before execution.
export const browserOpen = z.object({
  url: z.string().url().max(2000).describe('打开网址或开发服务器，例如 http://127.0.0.1:5173；与path、fileId三选一').optional(),
  path: z.string().min(1).max(1000).describe('当前工作目录内的HTML相对路径，例如 dist/index.html；与url、fileId三选一').optional(),
  fileId: z.string().uuid().describe('file_write返回的真实HTML成果ID；与url、path三选一，不能猜测').optional()
}).strict().superRefine((value, ctx) => {
  if (Object.values(value).filter(v => v !== undefined).length !== 1) ctx.addIssue({ code: 'custom', message: '打开网页必须且只能提供url、path、fileId中的一个，请填入真实目标' })
}).transform(value => value as BrowserOpen)
export const browserRead = z.object({ screenshot: z.boolean().default(false) }).strict()
type BrowserKey = 'Enter' | 'Tab' | 'Escape' | 'Space' | 'ArrowUp' | 'ArrowDown' | 'ArrowLeft' | 'ArrowRight'
export type BrowserAction = { action: 'click'; snapshot: string; ref: number } | { action: 'fill'; snapshot: string; ref: number; text: string } | { action: 'press'; key: BrowserKey } | { action: 'scroll'; pixels: number } | { action: 'back' | 'forward' | 'reload' | 'show' | 'close' }
// Flat input properties stay visible to model tool templates. Conditional fields
// remain mandatory at the execution boundary, even if a provider ignores refinements.
export const browserAction = z.object({
  action: z.enum(['click','fill','press','scroll','back','forward','reload','show','close']),
  snapshot: z.string().uuid().describe('click和fill必填，原样复制最近网页结果的snapshot UUID字符串，不能传网页正文').optional(),
  ref: z.number().int().min(1).max(100).describe('click和fill必填，从最近网页controls中选择整数ref').optional(),
  text: z.string().max(12000).describe('fill必填，填写的内容').optional(),
  key: z.enum(['Enter','Tab','Escape','Space','ArrowUp','ArrowDown','ArrowLeft','ArrowRight']).optional(),
  pixels: z.number().int().min(-3000).max(3000).optional()
}).strict().superRefine((value, ctx) => {
  const required = value.action === 'click' ? ['snapshot','ref'] : value.action === 'fill' ? ['snapshot','ref','text'] : value.action === 'press' ? ['key'] : value.action === 'scroll' ? ['pixels'] : []
  for (const key of required) if (value[key as keyof typeof value] === undefined) ctx.addIssue({code:'custom',path:[key],message:`${value.action}必须提供${key}`})
  for (const key of Object.keys(value)) if (key !== 'action' && !required.includes(key)) ctx.addIssue({code:'custom',path:[key],message:'此操作不使用这个字段'})
}).transform(value => value as BrowserAction)
export type BrowserPage = { kind: 'browser'; title: string; url: string; snapshot: string; text: string; controls: { ref: number; role: string; name: string; href?: string }[]; truncated: boolean; closed?: boolean }
export type BrowserStatus = { sessionId: string; title: string; url: string; loading: boolean; canBack: boolean; canForward: boolean; shown: boolean }
export const browserBounds = z.object({x:z.number().int().min(0).max(10000),y:z.number().int().min(44).max(10000),width:z.number().int().min(1).max(10000),height:z.number().int().min(1).max(10000)}).strict()
export type BrowserPort = {
  status(): BrowserStatus[];
  hide(sessionId: string): void;
  show(sessionId: string): void;
  layout(sessionId: string | undefined, bounds?: z.infer<typeof browserBounds>): void;
  open(sessionId: string, target: { url: string } | { root: string; path: string }, signal?: AbortSignal): Promise<BrowserPage>;
  read(sessionId: string, screenshot: boolean, signal?: AbortSignal): Promise<{ page: BrowserPage; image?: string }>;
  action(sessionId: string, action: BrowserAction, signal?: AbortSignal): Promise<BrowserPage>;
  close(): Promise<void>;
}
