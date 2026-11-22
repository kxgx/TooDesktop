import { z } from 'zod'
import modelConfig from '../../config/models.json' with { type: 'json' }
import { LocalModelRuntime, localJson, MODEL, MODEL_ENDPOINT } from '../integrations/local-model.ts'
import { LocalAIInstallation } from './installation.ts'
import { InferenceResources } from './resources.ts'
import type { LocalAIStatus } from '../contracts/index.ts'
import { aiChatRequestSchema, type AIChatRequest } from '../contracts/assistant.ts'
import { requestChat } from './chat.ts'
import { requestCost } from './model-router.ts'
import type { DownloadOptions } from './download.ts'
import { dirname, join } from 'node:path'
import { FlashNextService } from './flash-next-service.ts'
import { flashNextModel, managedModel, qwenIq4Model } from '../contracts/models.ts'

import { qwenIq4Deployment } from './qwen-iq4.ts'

export type AIMessage = { role: 'system' | 'user' | 'assistant'; content: string; images?: string[] }
export class LocalAIService {
  readonly model = MODEL
  readonly digest = modelConfig.language.digest
  readonly installation: LocalAIInstallation
  readonly flashNext: FlashNextService
  readonly qwenIq4: FlashNextService
  private state: LocalAIStatus
  private tasks = new Set<AbortController>()
  private pending = new Set<Promise<unknown>>()
  private closed = false
  private installController?: AbortController
  private activeController?: AbortController
  constructor(root: string, private runtime: LocalModelRuntime, private resources: InferenceResources, private changed: () => void, private record: (level: 'info' | 'error', message: string, details?: Record<string, unknown>) => void, downloads:DownloadOptions={}) {
    this.installation = new LocalAIInstallation(root, runtime, {...downloads,record:details=>record(details.event==='failed'?'error':'info','本地模型下载',details)})
    this.flashNext = new FlashNextService({ models: join(runtime.paths.models, 'flash-next'), runtime: join(dirname(runtime.paths.runtime), 'llama-flash-next'), data: join(root, 'flash-next'), logs: runtime.paths.logs }, resources, changed, record, { ...downloads, record: details => record(details.event === 'failed' ? 'error' : 'info', 'Flash-Next 下载', details) })
    this.qwenIq4 = new FlashNextService({ models: join(runtime.paths.models, 'qwen-iq4'), runtime: join(dirname(runtime.paths.runtime), 'llama-iq4'), data: join(root, 'qwen-iq4'), logs: runtime.paths.logs }, resources, changed, record, { ...downloads, record: details => record(details.event === 'failed' ? 'error' : 'info', 'Qwen IQ4 下载', details) }, qwenIq4Deployment)
    this.state = { model: MODEL, state: 'missing', stage: 'Qwen3.8 尚未安装', progress: 0, completedBytes: 0, totalBytes: this.installation.totalBytes }
    resources.register('qwen', () => this.runtime.stop())
    this.probe()
  }
  snapshot() { return { ...this.state } }
  modelStatus(id: string) { if (id === qwenIq4Model.id) return this.qwenIq4.snapshot(); if (id === flashNextModel.id) return this.flashNext.snapshot(); if (id !== managedModel.id) throw Error('未知的内置模型'); return this.snapshot() }
  probe(modelId = managedModel.id) { if (modelId === qwenIq4Model.id) return this.qwenIq4.probe(); if (modelId === flashNextModel.id) return this.flashNext.probe(); if (modelId !== managedModel.id) throw Error('未知的内置模型'); if (!this.tasks.size) this.set({ state: this.installation.ready() ? 'ready' : 'missing', stage: this.installation.ready() ? 'Qwen3.8 已就绪' : '首次使用时自动安装或校验 Qwen3.8', error: undefined }); return this.snapshot() }
  private set(patch: Partial<LocalAIStatus>) { this.state = { ...this.state, ...patch }; this.changed() }
  private task<T>(signal: AbortSignal, work: (signal: AbortSignal) => Promise<T>) {
    if (this.closed) return Promise.reject(new Error('本地 AI 服务正在关闭'))
    const controller = new AbortController(), combined = AbortSignal.any([signal, controller.signal]); this.tasks.add(controller)
    const promise = this.resources.run('qwen', combined, () => {this.activeController=controller;return work(combined)}).catch(error => {
      if(!this.activeController||this.activeController===controller)this.set({ state: combined.aborted ? (this.installation.ready() ? 'ready' : 'missing') : 'error', stage: combined.aborted ? '已暂停，下载断点已保留' : '本地 AI 处理失败', stopping:false, error: combined.aborted ? undefined : error instanceof Error&&error.message.includes('下载未完成')?error.message:'请重试或复制诊断信息' })
      this.record('error', combined.aborted ? '本地 AI 任务取消' : '本地 AI 任务失败', { error: error instanceof Error ? error.message.slice(0, 300) : '未知错误' }); throw error
    }).finally(() => { if(this.activeController===controller)this.activeController=undefined;this.tasks.delete(controller); this.pending.delete(promise) })
    this.pending.add(promise); return promise
  }
  private async ensure(signal: AbortSignal, progress:(stage:string)=>void=()=>{}) {
    await this.installation.ensure((stage, completedBytes, totalBytes,download) => {signal.throwIfAborted();this.set({ state: 'installing', stage, completedBytes, totalBytes, progress: completedBytes / totalBytes, error: undefined, download });progress(stage)}, signal)
  }
  install(modelId = managedModel.id) {
    if (modelId === qwenIq4Model.id) return this.qwenIq4.install()
    if (modelId === flashNextModel.id) return this.flashNext.install()
    if (modelId !== managedModel.id) throw Error('未知的内置模型')
    if (this.installController || this.tasks.size) return this.snapshot()
    this.set({state:'installing',stage:'准备安装 / 校验本地模型',error:undefined,download:undefined,stopping:false})
    const controller = this.installController = new AbortController()
    void this.task(controller.signal, async signal => { await this.ensure(signal); this.set({ state: 'ready', stage: 'Qwen3.8 已就绪', progress:1,error: undefined,download:undefined }) }).catch(() => {}).finally(() => { this.installController = undefined })
    return this.snapshot()
  }
  async cancelInstall(modelId = managedModel.id) { if (modelId === qwenIq4Model.id) return this.qwenIq4.cancelInstall(); if (modelId === flashNextModel.id) return this.flashNext.cancelInstall(); if (modelId !== managedModel.id) throw Error('未知的内置模型'); if(this.state.state!=='installing')return this.snapshot();this.set({stopping:true,stage:'正在暂停，保留下载断点'});const pending=[...this.pending];this.installController?.abort();for(const controller of this.tasks)controller.abort(new Error('本地模型安装已暂停'));await Promise.allSettled(pending);this.set({stopping:false});return this.snapshot() }
  async chat(input: AIChatRequest, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void = () => {}, modelId = managedModel.id) {
    if (modelId === qwenIq4Model.id) return this.qwenIq4.chat(input, signal, delta, progress)
    if (modelId === flashNextModel.id) return this.flashNext.chat(input, signal, delta, progress)
    if (modelId !== managedModel.id) throw Error('未知的内置模型')
    const request = aiChatRequestSchema.parse(input)
    // Conservative Unicode/token budget: never silently truncate a conversation or tool result.
    const imageCount = request.messages.reduce((sum, message) => sum + (message.images?.length || 0), 0)
    if (request.maxTokens > modelConfig.language.maxOutputTokens) throw new Error('请求超过内置模型的输出预算')
    if (requestCost(request) > modelConfig.language.contextLength) throw new Error('会话超过本地上下文容量，请压缩上下文后继续')
    progress('等待本地模型资源，其他生成任务结束后继续', true)
    return this.task(signal, async active => {
      progress('准备本地模型', true); await this.ensure(active,stage=>progress(stage,true)); active.throwIfAborted()
      this.set({ state: 'loading', stage: '加载 Qwen3.8', error: undefined, download:undefined })
      await this.runtime.start(); active.throwIfAborted()
      if (!(await this.runtime.status()).ready) throw new Error('本地 Qwen3.8 模型未通过校验')
      if (imageCount) {
        const metadata = await localJson<{ capabilities?: string[] }>(MODEL_ENDPOINT, '/api/show', { model: MODEL }, active, 60000)
        if (!metadata.capabilities?.includes('vision')) throw new Error('当前本地模型未提供视觉理解能力')
      }
      progress('正在本地处理', false); this.set({ state: 'running', stage: '正在本地处理助手请求' })
      try {
        const result = await requestChat(request, active, delta)
        if (result.stopReason === 'length') this.record('info', '本地回复达到单次输出预算，模型仍可用', { maxTokens: request.maxTokens, outputTokens: result.outputTokens, inputTokens: result.inputTokens })
        this.set({ state: 'ready', stage: 'Qwen3.8 已就绪' }); return result
      } finally { if (active.aborted) await this.runtime.stop() }
    })
  }
  async structured<T>(messages: AIMessage[], schema: z.ZodType<T>, signal: AbortSignal, progress: (stage: string) => void = () => {}): Promise<T> {
    const characters=messages.reduce((sum,item)=>sum+item.content.length,0), imageCount=messages.flatMap(item=>item.images||[]).length
    if (characters + imageCount * 2304 + 4096 > 32768 || imageCount > 36) throw new Error('本次参考素材或描述超过本地理解范围，请减少素材或缩短描述后重试')
    return this.task(signal, async active => {
      progress('准备本地理解模型'); await this.ensure(active,progress); active.throwIfAborted()
      this.set({ state: 'loading', stage: '加载 Qwen3.8', error: undefined,download:undefined }); await this.runtime.start(); active.throwIfAborted()
      const status = await this.runtime.status(); if (!status.ready) throw new Error('已安装模型与本地 Qwen3.8 清单不一致')
      const metadata = await localJson<{ capabilities?: string[] }>(MODEL_ENDPOINT, '/api/show', { model: MODEL }, active, 60000)
      if (messages.some(item => item.images?.length) && !metadata.capabilities?.includes('vision')) throw new Error('当前本地模型未提供视觉理解能力')
      progress('理解参考素材'); this.set({ state: 'running', stage: '正在本地理解素材与要求' })
      try {
        for (let attempt = 0; attempt < 2; attempt++) {
          active.throwIfAborted()
          const response = await localJson<{ message?: { content?: string }; done?: boolean; done_reason?: string }>(MODEL_ENDPOINT, '/api/chat', {
            model: MODEL, messages: attempt ? [...messages, { role: 'user', content: '上次输出未通过结构校验。请严格遵守 JSON Schema，完整输出所有必填字段与参考编号。' }] : messages,
            format: z.toJSONSchema(schema), think: false, stream: false, options: { temperature: 0.1, num_ctx: 32768, num_predict: 4096 }
          }, active, 300000).catch(error=>{ if(active.aborted)throw active.reason; throw new Error(`本地理解调用失败（${error instanceof Error && error.name==='TimeoutError' ? '超时' : '运行器异常'}），请复制诊断信息`) })
          if (response.done !== true || response.done_reason === 'length') throw new Error('本地理解输出未完整结束，请减少本次素材或描述长度')
          try { const value = schema.parse(JSON.parse(response.message?.content || '')); this.set({ state: 'ready', stage: 'Qwen3.8 已就绪' }); return value }
          catch { if (attempt) throw new Error('本地理解结果未通过校验，请重试') }
        }
        throw new Error('本地理解没有返回结果')
      } finally { if (active.aborted) await this.runtime.stop() }
    })
  }
  async close() { this.closed = true; for (const controller of this.tasks) controller.abort(); await Promise.allSettled([...this.pending, this.flashNext.close(), this.qwenIq4.close()]); await this.runtime.stop() }
}
