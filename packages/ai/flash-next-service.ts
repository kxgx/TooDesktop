import type { LocalAIStatus } from '../contracts/index.ts'
import { aiChatRequestSchema, aiToolCallSchema, type AIChatRequest } from '../contracts/assistant.ts'
import { flashNextModel, type ModelProfile } from '../contracts/models.ts'
import { z } from 'zod'
import { FlashNextInstallation, type FlashNextPaths, type LlamaModelFiles } from './flash-next-installation.ts'
import { FlashNextRuntime, type LlamaRuntimeOptions } from '../integrations/flash-next-runtime.ts'
import { InferenceResources } from './resources.ts'
import { requestEndpointChat } from './remote-chat.ts'
import { requestCost } from './model-router.ts'
import type { DownloadOptions } from './download.ts'

export type LlamaDeployment = { model: ModelProfile; resource: string; label: string; files?: LlamaModelFiles; runtime?: LlamaRuntimeOptions }
const defaultDeployment: LlamaDeployment = { model: flashNextModel, resource: 'flash-next', label: 'Flash-Next' }
export class FlashNextService {
  readonly installation: FlashNextInstallation
  readonly runtime: FlashNextRuntime
  private state: LocalAIStatus
  private tasks = new Set<AbortController>()
  private pending = new Set<Promise<unknown>>()
  private installing?: AbortController
  private active?: AbortController
  private closed = false
  constructor(paths: FlashNextPaths, private resources: InferenceResources, private changed: () => void, private record: (level: 'info' | 'error', message: string, details?: Record<string, unknown>) => void, downloads: DownloadOptions = {}, private deployment = defaultDeployment) {
    this.installation = new FlashNextInstallation(paths, downloads, deployment.files, deployment.label); this.runtime = new FlashNextRuntime(paths, line => record('info', `${deployment.label} 引擎`, { line }), deployment.runtime)
    this.state = { model: this.deployment.model.model, state: 'missing', stage: `${this.deployment.label} 尚未安装`, progress: 0, completedBytes: 0, totalBytes: this.installation.totalBytes }
    resources.register(deployment.resource, () => this.runtime.stop()); this.probe()
  }
  snapshot() { return { ...this.state } }
  private set(patch: Partial<LocalAIStatus>) { this.state = { ...this.state, ...patch }; this.changed() }
  probe() {
    if (!this.tasks.size) { const ready = this.installation.ready(); this.set({ state: ready ? 'ready' : 'missing', stage: ready ? `${this.deployment.label} 已就绪` : `首次使用时从国内源下载并校验 ${this.deployment.label}`, error: undefined }) }
    return this.snapshot()
  }
  private task<T>(signal: AbortSignal, work: (signal: AbortSignal) => Promise<T>) {
    if (this.closed) return Promise.reject(Error('本地 AI 服务正在关闭'))
    const controller = new AbortController(), combined = AbortSignal.any([signal, controller.signal]); this.tasks.add(controller)
    const promise = this.resources.run(this.deployment.resource, combined, async () => {
      this.active = controller
      try { return await work(combined) } finally { if (combined.aborted) await this.runtime.stop() }
    }).catch(error => {
      if (!this.active || this.active === controller) this.set({ state: combined.aborted ? (this.installation.ready() ? 'ready' : 'missing') : 'error', stage: combined.aborted ? '已停止，下载断点已保留' : `${this.deployment.label} 处理失败`, error: combined.aborted ? undefined : error instanceof Error ? error.message.slice(0, 500) : '请复制诊断', stopping: false })
      this.record(combined.aborted ? 'info' : 'error', combined.aborted ? `${this.deployment.label} 请求已取消` : `${this.deployment.label} 请求失败`, { stage: this.state.stage, error: combined.aborted ? undefined : error instanceof Error ? error.message.slice(0, 500) : '未知错误' }); throw error
    }).finally(() => { if (this.active === controller) this.active = undefined; this.tasks.delete(controller); this.pending.delete(promise) })
    this.pending.add(promise); return promise
  }
  private async ensure(signal: AbortSignal, progress: (stage: string) => void = () => {}) {
    await this.installation.ensure((stage, completedBytes, totalBytes, download) => {
      this.set({ state: 'installing', stage, completedBytes, totalBytes, progress: completedBytes / totalBytes, download, error: undefined }); progress(stage)
    }, signal)
  }
  install() {
    if (this.tasks.size || this.installing) return this.snapshot()
    const controller = this.installing = new AbortController()
    this.set({ state: 'installing', stage: `准备下载 / 校验 ${this.deployment.label}`, error: undefined, stopping: false })
    void this.task(controller.signal, async signal => { await this.ensure(signal); this.set({ state: 'ready', stage: `${this.deployment.label} 已就绪`, progress: 1, download: undefined }) }).catch(() => {}).finally(() => { this.installing = undefined })
    return this.snapshot()
  }
  async cancelInstall() {
    if (!this.installing && this.state.state !== 'installing') return this.snapshot()
    this.set({ stopping: true, stage: '正在暂停，保留下载断点' }); const pending = [...this.pending]
    this.installing?.abort(); for (const controller of this.tasks) controller.abort()
    await Promise.allSettled(pending); this.set({ stopping: false }); return this.snapshot()
  }
  async chat(input: AIChatRequest, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void) {
    const request = aiChatRequestSchema.parse(input)
    if (request.maxTokens > this.deployment.model.maxTokens || requestCost(request) > this.deployment.model.contextWindow) throw Error(`会话超过 ${this.deployment.label} 的上下文或输出容量，请压缩后继续`)
    progress('等待本地推理资源', true)
    return this.task(signal, async active => {
      await this.ensure(active, stage => progress(stage, true)); active.throwIfAborted()
      this.set({ state: 'loading', stage: `正在加载 ${this.deployment.label}，首次读取权重需要一些时间`, error: undefined, download: undefined }); progress(this.state.stage, true)
      await this.runtime.start(active); active.throwIfAborted()
      this.set({ state: 'running', stage: `${this.deployment.label} 正在本机处理` }); progress(this.state.stage, false)
      const result = await requestEndpointChat(request, { ...this.deployment.model, protocol: 'openai-compatible' }, this.runtime.key, active, delta, true)
      result.calls = z.array(aiToolCallSchema).max(16).parse(result.calls)
      this.set({ state: 'ready', stage: `${this.deployment.label} 已就绪` }); return result
    })
  }
  async close() { this.closed = true; for (const controller of this.tasks) controller.abort(); await Promise.allSettled([...this.pending]); await this.runtime.stop() }
}
