import { createHash } from 'node:crypto'
import { z } from 'zod'
import type { AIChatRequest, AIChatResult } from '../contracts/assistant.ts'
import type { ModelChoice, ModelProfile } from '../contracts/models.ts'
import type { AIMessage } from './service.ts'

type Router = {
  resolve(id?: string, revision?: number): ModelProfile
  chat(input: AIChatRequest, choice: ModelChoice, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void): Promise<AIChatResult>
}

/**
 * Structured (JSON) answers from the one model the whole app talks to: the model chosen in
 * 设置 → 对话与语音 → 谁来回答 (her bundled local model or the user's online connection). AI 创作 uses this
 * instead of a separate downloaded model, so every model call in TooDesktop goes to the same place.
 */
export class SharedModelStructured {
  constructor(private o: { router: Router; current(): string; ready(): Promise<{ modelId: string }> }) {}
  private profile(): ModelProfile | undefined { try { return this.o.router.resolve(this.o.current()) } catch { return undefined } }
  get model() { return this.profile()?.name ?? '尚未选择对话模型' }
  get digest() {
    const p = this.profile()
    return createHash('sha256').update(JSON.stringify(p ? [p.id, p.revision, p.protocol, p.baseUrl, p.model] : ['none'])).digest('hex')
  }
  async structured<T>(messages: AIMessage[], schema: z.ZodType<T>, signal: AbortSignal, progress: (stage: string) => void = () => {}): Promise<T> {
    progress('准备对话模型')
    const { modelId } = await this.o.ready(); signal.throwIfAborted()
    const profile = this.o.router.resolve(modelId) as ModelChoice
    const base: AIChatRequest['messages'] = messages.map(m => ({
      role: m.role, content: m.content,
      ...(profile.vision && m.images?.length ? { images: m.images.slice(0, 6).map(data => ({ data, mimeType: 'image/jpeg' as const })) } : {}),
    }))
    base.push({ role: 'user', content: `只输出一个 JSON 对象，不要解释，不要代码块。它必须符合这个 JSON Schema：${JSON.stringify(z.toJSONSchema(schema))}` })
    progress('理解参考素材与要求')
    for (let attempt = 0; attempt < 2; attempt++) {
      signal.throwIfAborted()
      const request: AIChatRequest = { messages: attempt ? [...base, { role: 'user', content: '上次输出不是符合要求的 JSON。请严格按 JSON Schema 完整输出所有必填字段，只输出 JSON。' }] : base, tools: [], maxTokens: Math.min(4096, profile.maxTokens) }
      const result = await this.o.router.chat(request, profile, signal, () => {}, stage => progress(stage))
      if (result.stopReason === 'length') throw new Error('对话模型的回答没有写完，请减少素材或缩短描述后重试')
      const text = result.text.replace(/<think>[\s\S]*?<\/think>/g, ''), start = text.indexOf('{'), end = text.lastIndexOf('}')
      try { return schema.parse(JSON.parse(text.slice(start, end + 1))) } catch { if (attempt) throw new Error('对话模型返回的结果格式不对，请重试；也可以在设置 → 运行方式里换一个模型') }
    }
    throw new Error('对话模型没有返回结果')
  }
}
