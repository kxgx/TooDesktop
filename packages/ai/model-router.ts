import { mkdirSync, readFileSync, existsSync, writeFileSync, renameSync } from 'node:fs'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { z } from 'zod'
import { managedModel, managedModels, modelProfileSchema, type ModelProfile, type ModelProfileInput, type ModelChoice } from '../contracts/models.ts'
import { aiChatRequestSchema, aiToolCallSchema, type AIChatRequest, type AIChatResult } from '../contracts/assistant.ts'
import type { LocalAIService } from './service.ts'
import type { InferenceResources } from './resources.ts'
import { requestEndpointChat } from './remote-chat.ts'
import { endpointUrl } from './model-endpoint.ts'
import { estimateTextTokens } from '../contracts/model-budget.ts'

export type SecretCodec = { encrypt(value: string): string; decrypt(value: string): string }
type SavedProfile = ModelProfileInput & { id: string; revision: number; secret?: string }
export const modelChoice = ({ id, revision, name, model, location, vision, tools, contextWindow, maxTokens }: ModelProfile): ModelChoice => ({ id, revision, name, model, location, vision, tools, contextWindow, maxTokens })
export function requestCost(request: AIChatRequest) {
  return estimateTextTokens(JSON.stringify({ ...request, messages: request.messages.map(({ images, ...message }) => message) })) + request.messages.reduce((sum, message) => sum + (message.images?.length || 0) * 2304, 0) + request.maxTokens + 1024
}
export class ModelRouter {
  private profiles: SavedProfile[] = []
  private path: string
  constructor(root: string, private local: Pick<LocalAIService, 'chat'> & Partial<Pick<LocalAIService, 'modelStatus'>>, private resources: InferenceResources, private secrets: SecretCodec) {
    mkdirSync(root, { recursive: true }); this.path = join(root, 'models.json')
    if (existsSync(this.path)) {
      const saved = z.object({ version: z.literal(1), profiles: z.array(modelProfileSchema.extend({ id: z.string().uuid(), revision: z.number().int().positive(), secret: z.string().optional() })).max(40) }).parse(JSON.parse(readFileSync(this.path, 'utf8')))
      // A saved address that is no longer allowed (say an http development backend after switching servers) is reported
      // when that connection is used; it must not stop the whole app from starting.
      this.profiles = saved.profiles
    }
  }
  list(): ModelProfile[] { return [...managedModels.map(profile => ({ ...profile, status: this.local.modelStatus?.(profile.id) })), ...this.profiles.map(({ secret, ...profile }) => ({ ...profile, hasKey: !!secret }))] }
  resolve(id = managedModel.id, revision?: number) {
    const model = this.list().find(item => item.id === id)
    if (!model) throw new Error('模型配置已移除，请重新选择模型')
    if (revision !== undefined && model.revision !== revision) throw new Error('模型配置已改变，请重新选择模型后发送；原任务不会改用新地址')
    return model
  }
  save(input: ModelProfileInput, key?: string) {
    const profile = modelProfileSchema.parse(input); endpointUrl(profile, '')
    if (profile.maxTokens + 4096 > profile.contextWindow) throw new Error('输出预算过大，请为历史消息和工具至少保留4096上下文')
    if (profile.location === 'local' && /(?:[:\-]cloud)$/.test(profile.model)) throw new Error('云端模型请选择远程接口')
    const old = profile.id ? this.profiles.find(item => item.id === profile.id) : undefined
    if (profile.id && (!old || old.revision !== profile.revision)) throw new Error('模型配置已改变，请重新打开设置')
    if (!old && this.profiles.length >= 40) throw new Error('最多保存40个模型配置')
    let secret = old?.secret
    if (key !== undefined) secret = key ? this.secrets.encrypt(key) : undefined
    const saved = { ...profile, id: old?.id || randomUUID(), revision: (old?.revision || 0) + 1, secret }
    this.persist([...this.profiles.filter(item => item.id !== saved.id), saved])
    return this.resolve(saved.id)
  }
  remove(id: string) { if (managedModels.some(model => model.id === id)) throw new Error('内置模型不能删除'); this.persist(this.profiles.filter(item => item.id !== id)) }
  private persist(profiles: SavedProfile[]) {
    writeFileSync(this.path + '.tmp', JSON.stringify({ version: 1, profiles }), { mode: 0o600 })
    renameSync(this.path + '.tmp', this.path); this.profiles = profiles
  }
  private key(id: string) {
    const secret = this.profiles.find(item => item.id === id)?.secret
    if (!secret) return undefined
    try { return this.secrets.decrypt(secret) } catch { throw new Error('此电脑无法解密保存的密钥，请在模型设置中重新填写') }
  }
  async test(id: string) {
    const profile = this.resolve(id)
    if (profile.protocol === 'managed') return { detail: '内置模型由应用在首次使用时安装和校验。', models: [profile.model] }
    const key = this.key(id)
    try {
      const response = await fetch(endpointUrl(profile, profile.protocol === 'ollama' ? 'api/tags' : 'models'), { redirect: 'error', signal: AbortSignal.timeout(15000), headers: key ? { Authorization: 'Bearer ' + key } : {} })
      if (!response.ok) { await response.body?.cancel(); throw new Error('HTTP ' + response.status) }
      if (!response.body) throw new Error('响应为空')
      const reader = response.body.getReader(), decoder = new TextDecoder(); let body = '', bytes = 0
      try { while (true) { const next = await reader.read(); if (next.done) break; bytes += next.value.byteLength; if (bytes > 1024 * 1024) throw new Error('响应过大'); body += decoder.decode(next.value, { stream: true }) }; body += decoder.decode() }
      finally { await reader.cancel().catch(() => {}); reader.releaseLock() }
      const payload = JSON.parse(body)
      const models: string[] = profile.protocol === 'ollama' ? z.object({ models: z.array(z.object({ name: z.string() })) }).parse(payload).models.map(item => item.name) : z.object({ data: z.array(z.object({ id: z.string() })) }).parse(payload).data.map(item => item.id)
      return { detail: models.includes(profile.model) ? '连接成功，已找到此模型。看图和工具能力以实际服务为准。' : '接口已连接，但列表中未找到填写的模型，请核对模型ID。', models: models.slice(0, 200) }
    } catch (error) {
      // R047: a wrong key is the usual first-run mistake; say so plainly instead of listing everything to check.
      if (error instanceof Error && /^HTTP 40[13]$/.test(error.message)) throw new Error('连接测试失败：API Key 不对或没有权限，请检查后重新填写（' + error.message + '）')
      throw new Error('连接测试失败，请检查地址、服务和密钥' + (error instanceof Error && /^HTTP \d+$/.test(error.message) ? '（' + error.message + '）' : ''))
    }
  }
  async chat(input: AIChatRequest, choice: ModelChoice, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void) {
    const profile = this.resolve(choice.id, choice.revision), request = aiChatRequestSchema.parse(input)
    if (request.maxTokens > profile.maxTokens) throw new Error('请求超过所选模型的输出预算')
    if (!profile.vision && request.messages.some(message => message.images?.length)) throw new Error('所选模型未启用看图能力，请切换视觉模型或使用不含图片的新会话')
    if (!profile.tools && request.tools.length) throw new Error('所选模型未启用工具调用')
    if (requestCost(request) > profile.contextWindow) throw new Error('会话超过所选模型的上下文容量，请新建会话或缩短要求')
    if (profile.protocol === 'managed') return this.local.chat(request, signal, delta, progress, profile.id)
    const key = this.key(profile.id)
    const work = async () => {
      signal.throwIfAborted(); progress(profile.location === 'remote' ? '正在请求远程模型' : '正在请求本机模型接口', false)
      try {
        const result = await requestEndpointChat(request, profile, key, signal, delta, false)
        result.calls = z.array(aiToolCallSchema).max(16).parse(result.calls)
        return result
      } catch (error) {
        if (signal.aborted) throw new Error('模型请求已取消')
        // Never copy provider response bodies, URLs or credentials into task receipts/logs.
        throw new Error(error instanceof Error && error.message.startsWith('模型接口') ? error.message : '模型接口返回异常或连接中断，请检查设置并复制诊断')
      }
    }
    if (profile.location === 'remote') return work()
    progress('等待本机推理资源', true)
    return this.resources.run('external-model', signal, work)
  }
}
