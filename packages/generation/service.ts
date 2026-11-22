import { randomUUID } from 'node:crypto'
import { rm } from 'node:fs/promises'
import type { Asset, GenerationJob, GenerationProject, H3RuntimeStatus } from '../contracts/index.ts'
import { AppError, Store } from '../core/store.ts'
import type { DiagnosticDetails, DiagnosticLevel } from '../core/diagnostics.ts'
import type { GenerationBackend, GenerationInput, GenerationProgress, GenerationResult } from './backend.ts'
import { GenerationCleanupError } from './backend.ts'
import { compileH3Project } from './project.ts'
import type { H3SetupManager } from './setup.ts'
import type { GenerationPreparer } from './preparation.ts'
import { GenerationActivityWatch } from './activity-watch.ts'

type Diagnostics = (level: DiagnosticLevel, message: string, details?: DiagnosticDetails) => void
const missingRuntime: H3RuntimeStatus = { status: 'missing', label: '正在检查 H3 生成环境', detail: '画布可以离线编辑和保存。', endpoint: 'http://127.0.0.1:8189', packages: [] }

export class GenerationService {
  runtime: H3RuntimeStatus = missingRuntime
  private queue: string[] = []
  private requests = new Map<string, GenerationInput>()
  private active?: { id: string; controller: AbortController }
  private activity?: GenerationActivityWatch
  private closing = false
  private submitting = new Set<string>()
  private unsubscribeSetup?: () => void
  constructor(private store: Store, private backend: GenerationBackend, private changed: () => void, private importOutput: (path: string, signal?: AbortSignal) => Promise<Asset>, private diagnostics: Diagnostics = () => {}, private setup?: H3SetupManager, private openLicenseFile: () => Promise<unknown> = async () => {}, private preparer?: GenerationPreparer, private activityClock: () => number = Date.now) {
    store.failInterruptedGenerationJobs()
    this.unsubscribeSetup = setup?.subscribe(settled => {
      const status = setup.snapshot()
      this.runtime = { ...this.runtime, setup: status }
      if (settled) {
        if (status.state === 'failed') this.diagnostics('error', 'H3 本地组件安装失败', { stage: status.stage, error: status.error, completedBytes: status.completedBytes, totalBytes: status.totalBytes })
        else if (status.state === 'cancelled') this.diagnostics('warn', 'H3 本地组件安装已暂停', { completedBytes: status.completedBytes, totalBytes: status.totalBytes })
        else if (status.state === 'ready') this.diagnostics('info', 'H3 本地组件安装完成', { activeProfileId: status.activeProfileId })
        void this.probe()
      }
      else this.changed()
    })
  }

  snapshot() { return { projects: this.store.generationProjects(), jobs: this.store.generationJobs(), runtime: this.runtime, attention: this.activity?.attention } }

  continueWaiting(jobId: string, detectedAt: string) {
    if (this.active?.id !== jobId || this.active.controller.signal.aborted) return
    if (this.activity?.continueWaiting(detectedAt)) {
      this.diagnostics('info', '用户选择继续等待生成', { jobId })
      this.changed()
    }
  }

  async probe() {
    try { this.runtime = { ...await this.backend.status(), ...(this.setup ? { setup: await this.setup.refresh() } : {}) } }
    catch (error) { this.runtime = { ...missingRuntime, status: 'error', label: '无法检查 H3 生成环境', detail: error instanceof Error ? error.message : String(error) }; this.diagnostics('error', 'H3 运行环境检查失败', { error }) }
    this.changed()
    return this.runtime
  }

  async activate(packageId: string) {
    if (this.active || this.queue.length) throw new AppError('busy', '请等待当前生成任务结束后再切换生成包')
    this.runtime = await this.backend.activate(packageId)
    this.diagnostics('info', '已切换 H3 生成包', { packageId })
    this.changed()
    return this.runtime
  }

  install(profileId: string, acceptedLicense: true) {
    if (!this.setup) throw new AppError('h3_setup_unavailable', '当前版本没有提供 H3 组件安装器')
    const status = this.setup.start(profileId, acceptedLicense)
    this.runtime = { ...this.runtime, setup: status }
    this.diagnostics('info', '开始安装 H3 本地组件', { profileId, totalBytes: status.totalBytes })
    this.changed()
    return status
  }

  openLicense() { return this.openLicenseFile() }

  cancelInstall() {
    if (!this.setup) throw new AppError('h3_setup_unavailable', '当前版本没有提供 H3 组件安装器')
    const status = this.setup.cancel()
    this.runtime = { ...this.runtime, setup: status }
    return status
  }

  save(project: GenerationProject) {
    for (const job of this.store.generationJobs().filter(job => job.projectId === project.id && ['queued', 'preparing', 'running', 'cancelling'].includes(job.state))) {
      const previous = this.store.generationProject(project.id)
      const before = previous.nodes.find(node => node.id === job.nodeId), after = project.nodes.find(node => node.id === job.nodeId)
      if (!before || !after || before.kind !== 'h3-generate' || after.kind !== 'h3-generate') throw new AppError('busy', '请先取消生成任务，再删除对应节点')
      const parameters = (node: typeof before) => JSON.stringify([node.prompt || '', node.variant, node.durationSeconds, node.aspectRatio, node.resolution, node.seed])
      const references = (value: GenerationProject) => JSON.stringify(value.edges.filter(edge => edge.target === job.nodeId).map(edge => [edge.source, edge.role || '']).sort((a, b) => a[0].localeCompare(b[0])))
      if (parameters(before) !== parameters(after) || references(previous) !== references(project)) throw new AppError('busy', '当前生成的输入已锁定，请在完成或取消后编辑')
    }
    return this.store.saveGenerationProject(project)
  }
  delete(id: string) {
    if (this.store.generationJobs().some(job => job.projectId === id && ['queued', 'preparing', 'running', 'cancelling'].includes(job.state))) throw new AppError('busy', '请先取消项目中的生成任务')
    this.store.deleteGenerationProject(id)
  }

  /** The newest successful result of a node, used as an upstream reference. */
  private latestOutput(projectId: string, owner: string) {
    const completed = this.store.generationJobs().filter(job => job.projectId === projectId && job.nodeId === owner && job.state === 'succeeded' && job.outputAssetId).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))[0]
    return completed?.outputAssetId ? this.store.asset(completed.outputAssetId) : undefined
  }

  async submit(project: GenerationProject, nodeId: string) {
    if (this.closing) throw new AppError('closing', '应用正在退出')
    const key = `${project.id}:${nodeId}`
    if (this.submitting.has(key) || this.store.generationJobs().some(job => job.projectId === project.id && job.nodeId === nodeId && ['queued', 'preparing', 'running', 'cancelling'].includes(job.state))) throw new AppError('busy', '这个节点已有生成任务，请等待完成或先取消')
    this.submitting.add(key)
    try {
    const saved = this.store.saveGenerationProject(project).project
    const compiled = compileH3Project(saved, nodeId, id => this.store.asset(id), owner => this.latestOutput(saved.id, owner))
    if (this.setup && !this.setup.snapshot().licenseAccepted) throw new AppError('h3_license_required', '使用前请阅读并接受 MiniMax H3 社区许可')
    const profile = this.setup?.profileFor(compiled.variant)
    if (profile && !profile.ready) throw new AppError('h3_model_missing', `请先安装${compiled.variant === 'fl2va' ? '首尾帧' : '全参考'} H3 模型`)
    const runtime = await this.backend.status(); this.runtime = runtime
    if (runtime.status === 'missing') throw new AppError('h3_runtime_missing', '尚未安装本地 H3 生成包；画布项目已经保存')
    if (runtime.status === 'error') throw new AppError('h3_runtime_error', runtime.detail)
    const activePackage = runtime.packages.find(pack => pack.active)
    if (!activePackage?.variants.includes(compiled.variant)) throw new AppError('h3_workflow_missing', `当前生成包不支持${compiled.variant === 'fl2va' ? '首尾帧' : '全参考'}工作流`)
    const input: GenerationInput = { ...compiled, references: compiled.references.map(reference => ({ ...reference, path: this.store.assetPath(reference.assetId) })) }
    const now = new Date().toISOString()
    if (this.closing) throw new AppError('closing', '应用正在退出')
    const job: GenerationJob = { id: randomUUID(), projectId: saved.id, nodeId, state: 'queued', progress: 0, stage: this.active ? '等待前一项生成' : '等待本地生成引擎', createdAt: now, updatedAt: now, input: structuredClone(compiled), package: { id: activePackage.id, version: activePackage.version } }
    this.store.saveGenerationJob(job); this.requests.set(job.id, input); this.queue.push(job.id); this.diagnostics('info', 'H3 生成任务已进入本地队列', { jobId: job.id, projectId: saved.id, variant: input.variant, references: input.references.length }); this.changed()
    void this.pump()
    return job
    } finally { this.submitting.delete(key) }
  }

  private update(id: string, patch: Partial<Omit<GenerationJob, 'id' | 'projectId' | 'nodeId' | 'createdAt'>>) {
    const current = this.store.generationJobs().find(job => job.id === id)
    if (!current) return
    this.store.saveGenerationJob({ ...current, ...patch, updatedAt: new Date().toISOString() })
    this.changed()
  }

  private async pump() {
    if (this.active || this.closing) return
    const id = this.queue.shift()
    if (!id) { await this.probe(); return }
    const input = this.requests.get(id), existing = this.store.generationJobs().find(job => job.id === id)
    if (!input || !existing || existing.state === 'cancelled') { this.requests.delete(id); void this.pump(); return }
    const controller = new AbortController(); this.active = { id, controller }
    const activity = this.activity = new GenerationActivityWatch(id, this.activityClock)
    const observe = (stage: string, signature: string, detailed = false) => {
      if (!controller.signal.aborted && activity.observe(stage, signature, detailed)) {
        this.diagnostics('info', '生成任务已恢复计算进展', { jobId: id, stage }); this.changed()
      }
    }
    const activityTimer = setInterval(() => {
      if (!controller.signal.aborted && activity.check()) {
        this.diagnostics('warn', '生成任务长时间没有新进展，等待用户选择', { ...activity.attention })
        this.changed()
      }
    }, 5000)
    activityTimer.unref()
    let lastWrite = 0, lastStage = ''
    this.update(id, { state: 'preparing', progress: 0.01, stage: '准备本地生成' })
    try {
      const report = (progress: GenerationProgress) => {
        if (controller.signal.aborted) return
        if (progress.statusUnavailable !== undefined) {
          if (activity.connection(progress.statusUnavailable)) {
            this.diagnostics(progress.statusUnavailable ? 'warn' : 'info', progress.statusUnavailable ? '暂时无法确认生成状态，等待用户选择' : '生成引擎状态查询已恢复', { jobId: id, ...activity.attention })
            this.changed()
          }
          return
        }
        observe(progress.stage, `${progress.stage}:${progress.progress}`, progress.activity)
        if (progress.activity) return
        const now = Date.now()
        if (progress.stage === lastStage && progress.progress < 1 && now - lastWrite < 300) return
        lastWrite = now; lastStage = progress.stage; this.update(id, { state: progress.progress >= 0.1 ? 'running' : 'preparing', progress: progress.progress, stage: progress.stage })
      }
      const preparation = await this.preparer?.prepare(input, controller.signal, stage => { observe(stage, stage); this.update(id,{stage,state:'preparing'}) })
      controller.signal.throwIfAborted()
      if (preparation) { this.update(id,{preparation}); this.diagnostics('info','本地生成意图已准备',{jobId:id,model:preparation.model,version:preparation.version,cached:preparation.cached,durationMs:preparation.durationMs}) }
      const execution = preparation ? {...input,prompt:preparation.prompt} : input
      const result: GenerationResult = await this.backend.run(id, execution, report, controller.signal)
      let asset: Asset
      try {
        controller.signal.throwIfAborted()
        this.update(id, { stage: '校验并保存视频' })
        observe('校验并保存视频', 'import')
        asset = await this.importOutput(result.path, controller.signal)
        controller.signal.throwIfAborted()
      } finally {
        if (result.disposable) await rm(result.path, { force: true }).catch(error => this.diagnostics('warn', '无法清理 H3 临时结果', { jobId: id, error }))
      }
      this.update(id, { state: 'succeeded', progress: 1, stage: '已加入素材库', outputAssetId: asset.id, error: undefined })
      this.diagnostics('info', 'H3 本地生成完成', { jobId: id, outputAssetId: asset.id })
    } catch (error) {
      const cancelled = controller.signal.aborted && !(error instanceof GenerationCleanupError)
      const currentProgress = this.store.generationJobs().find(job => job.id === id)?.progress ?? existing.progress
      const failedStage = this.store.generationJobs().find(job => job.id === id)?.stage ?? '准备本地生成'
      this.update(id, { state: cancelled ? 'cancelled' : 'failed', progress: cancelled ? 0 : Math.min(currentProgress, 0.99), stage: cancelled ? '已取消' : `${failedStage} · 失败`.slice(0, 200), error: cancelled ? undefined : (error instanceof Error ? error.message : String(error)).slice(0, 2000) })
      this.diagnostics(cancelled ? 'warn' : 'error', cancelled ? 'H3 生成任务已取消' : 'H3 本地生成失败', { jobId: id, stage: failedStage, error })
    } finally {
      clearInterval(activityTimer); this.activity = undefined
      this.requests.delete(id); this.active = undefined; if (!this.closing) { await this.probe(); void this.pump() }
    }
  }

  async cancel(id: string) {
    const job = this.store.generationJobs().find(item => item.id === id)
    if (!job) throw new AppError('generation_job_missing', '生成任务不存在')
    if (!['queued', 'preparing', 'running', 'cancelling'].includes(job.state)) return job
    if (this.active?.id === id) {
      this.activity = undefined
      this.update(id, { state: 'cancelling', stage: '正在取消，等待引擎清理' })
      this.active.controller.abort(new DOMException('用户取消生成', 'AbortError'))
    }
    else { this.queue = this.queue.filter(item => item !== id); this.requests.delete(id); this.update(id, { state: 'cancelled', progress: 0, stage: '已取消', error: undefined }) }
    return this.store.generationJobs().find(item => item.id === id)
  }

  async close() {
    this.closing = true
    for (const id of this.queue.splice(0)) this.update(id, { state: 'cancelled', progress: 0, stage: '应用退出，任务已取消' })
    this.active?.controller.abort(new DOMException('应用退出', 'AbortError'))
    while (this.active) await new Promise(resolve => setTimeout(resolve, 50))
    this.unsubscribeSetup?.(); await this.setup?.close(); await this.backend.close()
  }
}
