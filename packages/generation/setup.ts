import type { H3RuntimeStatus, H3SetupStatus } from '../contracts/index.ts'
import type { GenerationBackend } from './backend.ts'
import { H3ModelRepository } from './model-repository.ts'
import { H3RuntimeInstaller, type H3RuntimeInstallProgress } from './runtime-installer.ts'

type Listener = (settled: boolean) => void

export class H3SetupManager {
  private controller?: AbortController
  private task?: Promise<void>
  private listeners = new Set<Listener>()
  private current: H3SetupStatus
  constructor(readonly runtime: H3RuntimeInstaller, readonly models: H3ModelRepository, private backend: GenerationBackend) {
    this.current = {
      state: 'missing', stage: '尚未安装本地生成组件', progress: 0, completedBytes: 0,
      totalBytes: runtime.catalog.archive.bytes + runtime.catalog.core.bytes, engineReady: false,
      engineName: runtime.catalog.name, licenseAccepted: false, licenseName: models.catalog.license,
      profiles: models.catalog.profiles.map(profile => ({ id: profile.id, name: profile.name, variant: profile.variant, ready: false, installedBytes: 0, totalBytes: models.profile(profile.id).bytes }))
    }
  }

  snapshot() { return structuredClone(this.current) }
  subscribe(listener: Listener) { this.listeners.add(listener); return () => this.listeners.delete(listener) }
  private emit(settled = false) { for (const listener of this.listeners) listener(settled) }

  async refresh() {
    if (this.task) return this.snapshot()
    const [engine, licenseAccepted, ...profiles] = await Promise.all([this.runtime.status(), this.models.licenseAccepted(), ...this.models.catalog.profiles.map(profile => this.models.status(profile.id))])
    const mapped = this.models.catalog.profiles.map((profile, index) => ({ id: profile.id, name: profile.name, variant: profile.variant, ...profiles[index] }))
    const anyModels = mapped.some(profile => profile.ready), componentsReady = engine.ready && anyModels, ready = componentsReady && licenseAccepted
    const completedBytes = engine.installedBytes + Math.max(0, ...mapped.map(profile => profile.installedBytes))
    const totalBytes = engine.totalBytes + Math.max(0, ...mapped.map(profile => profile.totalBytes))
    const preserveFailure = !ready && (this.current.state === 'failed' || this.current.state === 'cancelled')
    this.current = {
      state: preserveFailure ? this.current.state : ready ? 'ready' : engine.ready || completedBytes ? 'partial' : 'missing',
      stage: preserveFailure ? this.current.stage : ready ? '本地生成组件已就绪' : componentsReady ? '请阅读并接受 MiniMax H3 社区许可' : engine.ready ? '请选择并安装一种 H3 模型' : completedBytes ? '安装尚未完成，可继续下载' : '尚未安装本地生成组件',
      progress: totalBytes ? completedBytes / totalBytes : 0, completedBytes, totalBytes, engineReady: engine.ready, engineName: engine.name, licenseAccepted, licenseName: this.models.catalog.license, profiles: mapped,
      ...(preserveFailure && this.current.error ? { error: this.current.error } : {})
    }
    return this.snapshot()
  }

  private update(stage: string, completedBytes: number, totalBytes: number, activeProfileId: string) {
    this.current = { ...this.current, state: 'installing', stage, progress: totalBytes ? Math.max(0, Math.min(1, completedBytes / totalBytes)) : 0, completedBytes, totalBytes, activeProfileId, error: undefined }
    this.emit()
  }

  start(profileId: string, acceptedLicense: true) {
    if (this.task) throw new Error('H3 本地组件正在安装')
    if (!this.current.licenseAccepted && acceptedLicense !== true) throw new Error('安装前需要接受 MiniMax H3 社区许可')
    const profile = this.models.profile(profileId), controller = new AbortController()
    this.controller = controller
    const runtimeBytes = this.runtime.catalog.archive.bytes + this.runtime.catalog.core.bytes
    this.current = { ...this.current, state: 'installing', stage: '准备安装 H3 本地组件', progress: 0, completedBytes: 0, totalBytes: runtimeBytes + profile.bytes, activeProfileId: profileId, licenseAccepted: true, error: undefined }
    this.task = this.install(profileId, profile.bytes, controller.signal).finally(() => { this.task = undefined; this.controller = undefined; this.emit(true) })
    return this.snapshot()
  }

  private async install(profileId: string, modelBytes: number, signal: AbortSignal) {
    const engine = await this.runtime.status(), runtimeBytes = engine.totalBytes, totalBytes = runtimeBytes + modelBytes
    try {
      if (!await this.models.licenseAccepted()) await this.models.acceptLicense()
      if (!engine.ready) {
        await this.runtime.install((progress: H3RuntimeInstallProgress) => this.update(progress.detail, progress.completedBytes, totalBytes, profileId), signal)
      }
      this.current = { ...this.current, engineReady: true }
      await this.models.install(profileId, progress => this.update(
        progress.stage === 'verifying' ? `校验模型 · ${progress.fileName}` : `下载模型 · ${progress.fileName}`,
        runtimeBytes + progress.profileCompletedBytes, totalBytes, profileId
      ), signal)
      this.update('启用 MiniMax H3 原生工作流', totalBytes, totalBytes, profileId)
      await this.backend.activate(this.runtime.catalog.packageId)
      await this.refreshAfterTask('ready', '本地生成组件已就绪')
    } catch (error) {
      const cancelled = signal.aborted
      this.current = { ...this.current, state: cancelled ? 'cancelled' : 'failed', stage: cancelled ? '安装已取消，稍后可断点续传' : '安装失败', error: cancelled ? undefined : error instanceof Error ? error.message : String(error) }
    }
  }

  private async refreshAfterTask(state: H3SetupStatus['state'], stage: string) {
    const engine = await this.runtime.status()
    const profiles = await Promise.all(this.models.catalog.profiles.map(async profile => ({ id: profile.id, name: profile.name, variant: profile.variant, ...await this.models.status(profile.id) })))
    this.current = { ...this.current, state, stage, progress: 1, completedBytes: this.current.totalBytes, engineReady: engine.ready, profiles, error: undefined }
  }

  cancel() {
    if (!this.controller) return this.snapshot()
    this.controller.abort(new DOMException('用户取消 H3 组件安装', 'AbortError'))
    return this.snapshot()
  }

  profileFor(variant: 'fl2va' | 'ref2va') { return this.current.profiles.find(profile => profile.variant === variant) }

  async close() {
    this.controller?.abort(new DOMException('应用退出，H3 组件安装已暂停', 'AbortError'))
    await this.task?.catch(() => {})
  }
}
