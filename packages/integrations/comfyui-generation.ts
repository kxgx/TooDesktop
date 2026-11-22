import { spawn, execFile, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, mkdirSync, readFileSync, readdirSync } from 'node:fs'
import { cpSync, renameSync, rmSync } from 'node:fs'
import { copyFile, rename, rm, writeFile } from 'node:fs/promises'
import { basename, dirname, extname, isAbsolute, join, relative, resolve } from 'node:path'
import { z } from 'zod'
import type { GenerationPackageInfo, H3RuntimeStatus } from '../contracts/index.ts'
import type { GenerationBackend, GenerationInput, GenerationProgress, GenerationResult } from '../generation/backend.ts'
import { GenerationCleanupError } from '../generation/backend.ts'
import { compileComfyH3Workflow, type ComfyPrompt, type GenerationFiles } from '../generation/comfy-workflow.ts'
import { childEnvironment, localJson } from './local-model.ts'

const identifier = z.string().regex(/^[a-z0-9][a-z0-9._-]{0,79}$/i)
const relativeFile = z.string().min(1).max(300).refine(value => !isAbsolute(value) && !value.split(/[\\/]/).includes('..'), '路径必须位于生成包内')
const engineManifestSchema = z.object({ schemaVersion: z.literal(1), id: identifier, name: z.string().min(1).max(100), version: z.string().min(1).max(50), kind: z.literal('comfyui'), python: relativeFile, main: relativeFile }).strict()
const workflowSchema = z.object({ template: relativeFile }).strict()
const packageManifestSchema = z.object({
  schemaVersion: z.literal(1), id: identifier, name: z.string().min(1).max(100), version: z.string().min(1).max(50), model: z.literal('MiniMax-H3'),
  compatibleEngineIds: z.array(identifier).min(1).max(20), workflows: z.object({ fl2va: workflowSchema.optional(), ref2va: workflowSchema.optional() }).strict(), extraModelPaths: relativeFile.optional()
}).strict()
const MANAGED_PORT = 8189
class GenerationStatusUnavailable extends Error {}
const activeSchema = z.object({ schemaVersion: z.literal(1), engineId: identifier, packageId: identifier, port: z.number().int().min(1024).max(65535).default(MANAGED_PORT) }).strict()

type EngineManifest = z.infer<typeof engineManifestSchema>
type PackageManifest = z.infer<typeof packageManifestSchema>
type ActiveConfig = z.infer<typeof activeSchema>
type InstalledPackage = { root: string; manifest: PackageManifest }
type InstalledEngine = { root: string; manifest: EngineManifest }
type ComfyOutput = { filename?: unknown; subfolder?: unknown; type?: unknown }

const wait = (milliseconds: number, signal: AbortSignal) => new Promise<void>((resolveWait, reject) => {
  if (signal.aborted) return reject(signal.reason)
  const timer = setTimeout(done, milliseconds)
  function done() { signal.removeEventListener('abort', aborted); resolveWait() }
  function aborted() { clearTimeout(timer); reject(signal.reason) }
  signal.addEventListener('abort', aborted, { once: true })
})

function within(root: string, path: string) {
  const result = resolve(root, path), relation = relative(resolve(root), result)
  if (!relation || (!relation.startsWith('..') && !isAbsolute(relation))) return result
  throw new Error('生成包路径超出安装目录')
}

function readJson(path: string) { return JSON.parse(readFileSync(path, 'utf8')) as unknown }

export class ComfyUIGenerationBackend implements GenerationBackend {
  private child?: ChildProcess
  private stoppingChildren = new WeakSet<ChildProcess>()
  private activeJob?: string
  private shutdown?: Promise<void>
  private recoveryRequired = false
  private childReserveGb?: number
  private engineFailure?: Error
  private activityListener?: () => void
  constructor(private root: string, private record: (level: 'info' | 'warn' | 'error', message: string, details?: Record<string, unknown>) => void = () => {}, bundledPackagesRoot?: string) {
    mkdirSync(join(root, 'engines'), { recursive: true })
    mkdirSync(join(root, 'packages'), { recursive: true })
    mkdirSync(join(root, 'results'), { recursive: true })
    for (const folder of ['diffusion_models', 'text_encoders', 'vae', 'loras']) mkdirSync(join(root, 'models', folder), { recursive: true })
    if (bundledPackagesRoot && existsSync(bundledPackagesRoot)) this.syncBundledPackages(bundledPackagesRoot)
  }

  private syncBundledPackages(sourceRoot: string) {
    for (const entry of readdirSync(sourceRoot, { withFileTypes: true }).filter(item => item.isDirectory())) {
      const source = join(sourceRoot, entry.name)
      try {
        const manifest = packageManifestSchema.parse(readJson(join(source, 'package.json')))
        if (manifest.id !== entry.name) throw new Error('内置生成包目录与清单 ID 不一致')
        const target = join(this.root, 'packages', manifest.id)
        try {
          const installed = packageManifestSchema.parse(readJson(join(target, 'package.json')))
          if (installed.version === manifest.version) continue
        } catch {}
        const staging = join(this.root, 'packages', `.${manifest.id}.staging`)
        rmSync(staging, { recursive: true, force: true })
        cpSync(source, staging, { recursive: true, force: true })
        const staged = { root: staging, manifest: packageManifestSchema.parse(readJson(join(staging, 'package.json'))) }
        this.validatePackageFiles(staged)
        rmSync(target, { recursive: true, force: true })
        renameSync(staging, target)
        this.record('info', '已安装内置 H3 工作流包', { packageId: manifest.id, version: manifest.version })
      } catch (error) {
        this.record('error', '无法安装内置 H3 工作流包', { directory: entry.name, error })
      }
    }
  }

  private installedPackages(): InstalledPackage[] {
    return readdirSync(join(this.root, 'packages'), { withFileTypes: true }).filter(entry => entry.isDirectory()).flatMap(entry => {
      const root = join(this.root, 'packages', entry.name), file = join(root, 'package.json')
      try { return [{ root, manifest: packageManifestSchema.parse(readJson(file)) }] }
      catch (error) { this.record('warn', '忽略无效的生成包清单', { directory: entry.name, error }); return [] }
    })
  }

  private engine(id: string): InstalledEngine {
    const root = join(this.root, 'engines', id), manifest = engineManifestSchema.parse(readJson(join(root, 'engine.json')))
    if (manifest.id !== id) throw new Error('ComfyUI 引擎目录与清单 ID 不一致')
    return { root, manifest }
  }

  private validatePackageFiles(pack: InstalledPackage) {
    for (const descriptor of Object.values(pack.manifest.workflows)) {
      if (descriptor && !existsSync(within(pack.root, descriptor.template))) throw new Error(`H3 生成包缺少工作流 ${descriptor.template}`)
    }
    if (pack.manifest.extraModelPaths && !existsSync(within(pack.root, pack.manifest.extraModelPaths))) throw new Error(`H3 生成包缺少模型路径配置 ${pack.manifest.extraModelPaths}`)
  }

  private active(): { config: ActiveConfig; pack: InstalledPackage; engine: InstalledEngine; endpoint: string } {
    const config = activeSchema.parse(readJson(join(this.root, 'active.json')))
    const pack = this.installedPackages().find(item => item.manifest.id === config.packageId)
    if (!pack) throw new Error(`当前 H3 生成包 ${config.packageId} 不存在`)
    this.validatePackageFiles(pack)
    const engine = this.engine(config.engineId)
    if (!pack.manifest.compatibleEngineIds.includes(engine.manifest.id)) throw new Error('当前 H3 生成包与所选 ComfyUI 引擎不兼容')
    return { config, pack, engine, endpoint: `http://127.0.0.1:${config.port}` }
  }

  private packageInfo(activePackageId?: string): GenerationPackageInfo[] {
    return this.installedPackages().map(item => ({
      id: item.manifest.id, name: item.manifest.name, version: item.manifest.version, model: item.manifest.model,
      variants: (['fl2va', 'ref2va'] as const).filter(variant => Boolean(item.manifest.workflows[variant])), active: item.manifest.id === activePackageId
    }))
  }

  async status(): Promise<H3RuntimeStatus> {
    const packages = this.packageInfo()
    if (!existsSync(join(this.root, 'active.json'))) return { status: 'missing', label: packages.length ? '尚未选择 H3 生成包' : '未安装 H3 生成包', detail: '生成引擎、共享模型与工作流包独立安装，画布项目可以先编辑和保存。', endpoint: `http://127.0.0.1:${MANAGED_PORT}`, packages }
    try {
      const active = this.active(), listed = this.packageInfo(active.pack.manifest.id)
      if (!existsSync(within(active.engine.root, active.engine.manifest.python)) || !existsSync(within(active.engine.root, active.engine.manifest.main))) throw new Error('ComfyUI 引擎文件不完整')
      const online = await localJson<unknown>(active.endpoint, '/system_stats', undefined, undefined, 1200).then(() => true, () => false)
      if (!online) return { status: 'stopped', label: 'H3 生成引擎未启动', detail: `${active.pack.manifest.name} ${active.pack.manifest.version} 已安装，将在首次生成时后台启动。`, endpoint: active.endpoint, activePackageId: active.pack.manifest.id, packages: listed }
      if (!this.child || this.child.exitCode !== null) return { status: 'error', label: '检测到非托管 ComfyUI', detail: `${active.endpoint} 已被其他进程占用。TooDesktop 不会接管或复用来源不明的推理服务。`, endpoint: active.endpoint, activePackageId: active.pack.manifest.id, packages: listed }
      return { status: this.activeJob ? 'busy' : 'ready', label: this.activeJob ? 'H3 正在生成' : 'H3 本地生成已就绪', detail: `${active.pack.manifest.name} ${active.pack.manifest.version} · ComfyUI ${active.engine.manifest.version}`, endpoint: active.endpoint, activePackageId: active.pack.manifest.id, packages: listed }
    } catch (error) {
      return { status: 'error', label: 'H3 生成包不可用', detail: error instanceof Error ? error.message : String(error), endpoint: `http://127.0.0.1:${MANAGED_PORT}`, packages }
    }
  }

  async activate(packageId: string) {
    const pack = this.installedPackages().find(item => item.manifest.id === packageId)
    if (!pack) throw new Error('要切换的 H3 生成包不存在')
    this.validatePackageFiles(pack)
    const engineId = pack.manifest.compatibleEngineIds.find(id => {
      try { this.engine(id); return true } catch { return false }
    })
    if (!engineId) throw new Error('没有安装与该生成包兼容的 ComfyUI 引擎')
    await this.close()
    const temporary = join(this.root, 'active.json.partial')
    await writeFile(temporary, JSON.stringify({ schemaVersion: 1, engineId, packageId, port: MANAGED_PORT }, null, 2), { flag: 'w' })
    await rename(temporary, join(this.root, 'active.json'))
    return this.status()
  }

  private async ensureRunning(active: ReturnType<ComfyUIGenerationBackend['active']>, request: GenerationInput, signal: AbortSignal) {
    const reserveGb = active.engine.manifest.id === 'comfyui-0.34.0-win-cu130' && request.variant === 'ref2va' && request.durationSeconds >= 8 && request.references.some(reference => reference.kind === 'video') ? 10 : undefined
    if (this.shutdown) await this.shutdown
    if (this.recoveryRequired) { await this.close(); this.recoveryRequired = false }
    if (this.child && this.childReserveGb !== reserveGb) await this.close()
    signal.throwIfAborted()
    if (this.child && this.child.exitCode === null) {
      if (await localJson(active.endpoint, '/system_stats', undefined, signal, 1500).then(() => true, () => false)) return
      // Do not overwrite ownership of an unresponsive process with a second child.
      this.recoveryRequired = true; await this.close(); this.recoveryRequired = false
      signal.throwIfAborted()
    }
    if (await localJson(active.endpoint, '/system_stats', undefined, signal, 1000).then(() => true, () => false)) throw new Error(`${active.endpoint} 已被非托管 ComfyUI 占用`)
    const python = within(active.engine.root, active.engine.manifest.python), main = within(active.engine.root, active.engine.manifest.main)
    const comfyRoot = dirname(main), input = join(this.root, 'exchange', 'input'), output = join(this.root, 'exchange', 'output'), user = join(this.root, 'user')
    mkdirSync(input, { recursive: true }); mkdirSync(output, { recursive: true }); mkdirSync(user, { recursive: true }); mkdirSync(join(this.root, 'logs'), { recursive: true })
    const args = [main, '--listen', '127.0.0.1', '--port', String(active.config.port), '--disable-auto-launch', '--input-directory', input, '--output-directory', output, '--user-directory', user]
    // Use the native allocator and synchronous model transfers for this pinned Windows H3 engine.
    // This does not change inference precision, reference frames, or sampling parameters.
    if (active.engine.manifest.id === 'comfyui-0.34.0-win-cu130') args.push('--disable-cuda-malloc', '--disable-async-offload', '--disable-pinned-memory', '--disable-dynamic-vram', '--disable-smart-memory')
    // Long multimodal prompts expand far beyond their text length. Leave room for activations
    // instead of letting WDDM silently page a fully resident text encoder on the 24 GB baseline.
    if (reserveGb !== undefined) args.push('--reserve-vram', String(reserveGb))
    const modelRoot = join(this.root, 'models').replaceAll('\\', '/')
    const sharedModelPaths = join(this.root, 'shared-model-paths.yaml')
    await writeFile(sharedModelPaths, `too_desktop_shared:\n  base_path: ${JSON.stringify(modelRoot)}\n  is_default: true\n  diffusion_models: diffusion_models\n  text_encoders: text_encoders\n  vae: vae\n  loras: loras\n`, { flag: 'w' })
    args.push('--extra-model-paths-config', sharedModelPaths)
    if (active.pack.manifest.extraModelPaths) args.push('--extra-model-paths-config', within(active.pack.root, active.pack.manifest.extraModelPaths))
    const env = childEnvironment(); delete env.HTTPS_PROXY
    Object.assign(env, { HF_HUB_OFFLINE: '1', TRANSFORMERS_OFFLINE: '1', HF_HUB_DISABLE_TELEMETRY: '1', NO_PROXY: 'localhost,127.0.0.1,::1', PYTHONFAULTHANDLER: '1', PYTHONUNBUFFERED: '1' })
    if (process.env.TOO_H3_CUDA_DEBUG === '1') env.CUDA_LAUNCH_BLOCKING = '1'
    const log = createWriteStream(join(this.root, 'logs', 'comfyui.log'), { flags: 'a' })
    const child = spawn(python, args, { cwd: comfyRoot, windowsHide: true, env, stdio: ['ignore', 'pipe', 'pipe'] })
    this.engineFailure = undefined
    this.child = child; this.childReserveGb = reserveGb; child.stdout?.pipe(log, { end: false }); child.stderr?.pipe(log, { end: false })
    let activityTail = '', lastActivityLine = ''
    const observeOutput = (chunk: Buffer) => {
      const lines = (activityTail + chunk.toString('utf8')).split(/[\r\n]/)
      activityTail = (lines.pop() || '').slice(-4096)
      for (const line of lines) {
        const marker = line.match(/TooDesktop H3 (?:encoder MLP|sampler MLP|attention) \d+:/)?.[0]
        if (marker && marker !== lastActivityLine && this.child === child) {
          lastActivityLine = marker; this.activityListener?.()
        }
      }
    }
    child.stdout?.on('data', observeOutput); child.stderr?.on('data', observeOutput)
    log.on('error', error => this.record('error', '无法写入 ComfyUI 日志', { error }))
    let stderrTail = '', workerFailed = false
    child.stderr?.on('data', (chunk: Buffer) => {
      stderrTail = (stderrTail + chunk.toString('utf8')).slice(-4096)
      if (!workerFailed && this.child === child && /Exception in thread[^\r\n]*prompt_worker/.test(stderrTail)) {
        workerFailed = true
        this.engineFailure = new Error('生成引擎执行线程已退出，请复制诊断信息后重试')
        this.record('error', 'ComfyUI 执行线程崩溃', { pid: child.pid, jobId: this.activeJob })
      }
    })
    let launchError: Error | undefined
    child.once('error', error => { launchError = error })
    child.once('close', code => {
      log.end()
      const intentional = this.stoppingChildren.delete(child)
      if (this.child === child) this.child = undefined
      this.record(code && !intentional ? 'error' : 'info', intentional ? 'ComfyUI 生成引擎已正常停止' : 'ComfyUI 生成引擎已退出', { code })
    })
    this.record('info', '正在后台启动 ComfyUI 生成引擎', { engine: active.engine.manifest.id, version: active.engine.manifest.version, package: active.pack.manifest.id, pid: child.pid, reserveVramGb: reserveGb, cudaLaunchBlocking: env.CUDA_LAUNCH_BLOCKING === '1', memoryOptions: args.filter(arg => arg.startsWith('--disable-')) })
    for (let attempt = 0; attempt < 240; attempt++) {
      if (launchError) throw launchError
      if (child.exitCode !== null) throw new Error(`ComfyUI 启动失败（${child.exitCode}），请复制诊断信息`)
      if (await localJson(active.endpoint, '/system_stats', undefined, signal, 1000).then(() => true, () => false)) return
      await wait(500, signal)
    }
    throw new Error('ComfyUI 在 120 秒内没有完成启动，请复制诊断信息')
  }

  private workflow(active: ReturnType<ComfyUIGenerationBackend['active']>, input: GenerationInput, files: GenerationFiles, jobId: string) {
    const descriptor = active.pack.manifest.workflows[input.variant]
    if (!descriptor) throw new Error(`当前生成包不支持 ${input.variant === 'fl2va' ? '首尾帧' : '全参考'}模式`)
    return compileComfyH3Workflow(readJson(within(active.pack.root, descriptor.template)), input, files, `TooDesktop/${jobId}`)
  }

  private async progressSocket(endpoint: string, clientId: string, prompt: ComfyPrompt, onProgress: (progress: GenerationProgress) => void, signal: AbortSignal) {
    if (typeof WebSocket === 'undefined') return undefined
    const socket = new WebSocket(`${endpoint.replace(/^http/, 'ws')}/ws?clientId=${encodeURIComponent(clientId)}`)
    const socketJobId = this.activeJob
    const samplerId = Object.entries(prompt).find(([, node]) => node.class_type === 'SamplerCustomAdvanced')?.[0]
    let highestProgress = 0.08
    let samplerProgress = ''
    const report = (progress: number, stage: string) => { highestProgress = Math.max(highestProgress, progress); onProgress({ progress: highestProgress, stage }) }
    socket.addEventListener('message', event => {
      if (this.activeJob !== socketJobId || typeof event.data !== 'string') return
      try {
        const message = JSON.parse(event.data) as { type?: string; data?: Record<string, any> }
        if (message.type === 'execution_error') {
          this.engineFailure = new Error('ComfyUI 执行 H3 工作流失败，请复制诊断信息')
          this.record('error', 'ComfyUI 推送执行失败', { jobId: this.activeJob, promptId: message.data?.prompt_id, nodeType: message.data?.node_type, exceptionType: message.data?.exception_type,
            error: typeof message.data?.exception_message === 'string' ? message.data.exception_message.slice(0, 1500) : undefined })
        } else if (message.type === 'progress_state' && samplerId && message.data?.nodes?.[samplerId]) {
          const state = message.data.nodes[samplerId], value = Number(state.value), maximum = Number(state.max)
          const key = `${value}/${maximum}`
          // ComfyUI first advertises a generic 0/1 node, then actual sampler steps.
          // Later node updates include the unchanged sampler too: do not replace decoding with stale sampling text.
          if (Number.isFinite(value) && Number.isFinite(maximum) && maximum > 0 && key !== samplerProgress) {
            samplerProgress = key
            report(0.12 + 0.7 * Math.max(0, Math.min(1, value / maximum)), maximum === 1 ? (value === 0 ? '准备采样' : '采样完成') : `H3 采样 ${Math.round(value)} / ${Math.round(maximum)}`)
          }
        } else if (message.type === 'executing' && typeof message.data?.node === 'string') {
          const kind = prompt[message.data.node]?.class_type
          const stage = kind === 'VAEDecode' ? '解码视频' : kind === 'VAEDecodeAudio' ? '解码音频' : kind === 'CreateVideo' || kind === 'SaveVideo' ? '合成有声视频' : kind?.startsWith('MiniMaxH3') ? '编码提示词与参考' : undefined
          if (stage) report(kind === 'SaveVideo' ? 0.94 : kind === 'CreateVideo' ? 0.92 : kind?.startsWith('MiniMaxH3') ? 0.1 : 0.86, stage)
        }
      } catch {}
    })
    await new Promise<void>(resolveOpen => {
      let settled = false
      const finish = () => { if (settled) return; settled = true; clearTimeout(timer); resolveOpen() }
      const timer = setTimeout(finish, 1500)
      socket.addEventListener('open', finish, { once: true })
      socket.addEventListener('error', finish, { once: true })
    })
    if (socket.readyState !== WebSocket.OPEN) { try { socket.close() } catch {}; return undefined }
    signal.addEventListener('abort', () => { try { socket.close() } catch {} }, { once: true })
    return socket
  }

  private outputFromHistory(value: unknown, outputRoot: string) {
    const files: ComfyOutput[] = []
    const visit = (entry: unknown) => {
      if (Array.isArray(entry)) { for (const child of entry) visit(child); return }
      if (!entry || typeof entry !== 'object') return
      const item = entry as Record<string, unknown>
      if (typeof item.filename === 'string') files.push(item)
      else for (const child of Object.values(item)) visit(child)
    }
    visit(value)
    const output = files.find(item => typeof item.filename === 'string' && ['.mp4', '.webm', '.mov'].includes(extname(item.filename).toLowerCase()))
    if (!output || typeof output.filename !== 'string') throw new Error('ComfyUI 已完成，但工作流没有返回视频文件')
    const subfolder = typeof output.subfolder === 'string' ? output.subfolder : ''
    if (basename(output.filename) !== output.filename || isAbsolute(subfolder) || subfolder.split(/[\\/]/).includes('..')) throw new Error('ComfyUI 返回了无效输出路径')
    const source = within(outputRoot, join(subfolder, output.filename))
    if (!existsSync(source)) throw new Error('ComfyUI 返回的视频文件不存在')
    return source
  }

  private async poll<T>(endpoint: string, path: string, signal: AbortSignal, timeoutMs: number): Promise<T> {
    for (let attempt = 1; ; attempt++) {
      if (this.engineFailure) throw this.engineFailure
      try { return await localJson<T>(endpoint, path, undefined, signal, timeoutMs) }
      catch (error) {
        signal.throwIfAborted()
        if (this.engineFailure) throw this.engineFailure
        const transient = error instanceof TypeError || (error instanceof Error && error.name === 'TimeoutError')
        if (!transient || !this.child || this.child.exitCode !== null) throw error
        this.record('warn', 'ComfyUI 状态查询暂未响应', { path, attempt, pid: this.child.pid, error })
        if (attempt >= 3) throw new GenerationStatusUnavailable('生成引擎连续三次未响应', { cause: error })
        // A busy CUDA extension can briefly hold Python's GIL. Do not confuse one missed poll with a lost task.
        await wait(500, signal)
      }
    }
  }

  async run(jobId: string, input: GenerationInput, onProgress: (progress: GenerationProgress) => void, signal: AbortSignal): Promise<GenerationResult> {
    const active = this.active()
    if (this.activeJob) throw new Error('H3 生成引擎正在处理另一项任务')
    this.activeJob = jobId
    let latestProgress: GenerationProgress = { progress: 0.03, stage: '启动本地生成引擎' }
    const report = (progress: GenerationProgress) => { latestProgress = progress; onProgress(progress) }
    this.activityListener = () => { if (!signal.aborted && this.activeJob === jobId) onProgress({ ...latestProgress, activity: true }) }
    const jobInput = join(this.root, 'exchange', 'input', 'too-desktop', jobId)
    let progressSocket: WebSocket | undefined
    let promptId: string | undefined
    try {
      report({ progress: 0.03, stage: '启动本地生成引擎' }); await this.ensureRunning(active, input, signal)
      mkdirSync(jobInput, { recursive: true })
      const files: Record<'image' | 'video' | 'audio', string[]> = { image: [], video: [], audio: [] }
      for (let index = 0; index < input.references.length; index++) {
        const reference = input.references[index], file = `${String(index + 1).padStart(2, '0')}-${basename(reference.path)}`
        await copyFile(reference.path, join(jobInput, file)); files[reference.kind].push(`too-desktop/${jobId}/${file}`)
      }
      onProgress({ progress: 0.08, stage: '编译 H3 工作流' })
      const prompt = this.workflow(active, input, files, jobId), clientId = `too-desktop-${jobId}`
      progressSocket = await this.progressSocket(active.endpoint, clientId, prompt, report, signal)
      const queued = await localJson<{ prompt_id?: string; error?: unknown }>(active.endpoint, '/prompt', { prompt, client_id: clientId }, signal, 30000)
      if (!queued.prompt_id) throw new Error(`ComfyUI 拒绝了工作流：${JSON.stringify(queued.error || queued).slice(0, 800)}`)
      promptId = queued.prompt_id
      report({ progress: 0.1, stage: '等待生成引擎执行' })
      this.record('info', 'H3 任务已提交到本地 ComfyUI', { jobId, promptId: queued.prompt_id, variant: input.variant, references: input.references.length,
        referenceCounts: { image: files.image.length, video: files.video.length, audio: files.audio.length },
        referenceVideoAdapter: Object.values(prompt).some(node => node.class_type === 'TooDesktopReferenceVideo') ? '24fps' : 'native',
        packageVersion: active.pack.manifest.version })
      let absentChecks = 0, queryUnavailable = false
      while (true) {
        signal.throwIfAborted()
        if (this.engineFailure) throw this.engineFailure
        try {
        const history = await this.poll<Record<string, any>>(active.endpoint, `/history/${encodeURIComponent(queued.prompt_id)}`, signal, 10000)
        const record = history[queued.prompt_id]
        if (record) {
          const messages = record.status?.messages as unknown[] | undefined
          if (record.status?.status_str === 'error' || messages?.some(message => Array.isArray(message) && message[0] === 'execution_error')) {
            const failure = messages?.find(message => Array.isArray(message) && message[0] === 'execution_error') as [string, Record<string, unknown>] | undefined
            this.record('error', 'ComfyUI 节点执行失败', { jobId, promptId, nodeType: failure?.[1]?.node_type, exceptionType: failure?.[1]?.exception_type,
              error: typeof failure?.[1]?.exception_message === 'string' ? failure[1].exception_message.slice(0, 1500) : undefined })
            throw new Error('ComfyUI 执行 H3 工作流失败，请复制诊断信息')
          }
          if (record.status?.completed) {
            if (queryUnavailable) onProgress({ ...latestProgress, statusUnavailable: false })
            report({ progress: 0.96, stage: '导入生成结果' })
            const source = this.outputFromHistory(record.outputs, join(this.root, 'exchange', 'output'))
            const destination = join(this.root, 'results', `${jobId}${extname(source).toLowerCase()}`)
            await copyFile(source, destination)
            await rm(source, { force: true }).catch(error => this.record('warn', '无法清理 ComfyUI 临时输出', { jobId, error }))
            onProgress({ progress: 1, stage: '生成完成' })
            return { path: destination, disposable: true }
          }
        }
        const queue = await this.poll<{ queue_running: unknown[][]; queue_pending: unknown[][] }>(active.endpoint, '/queue', signal, 5000)
        if (queryUnavailable) { queryUnavailable = false; onProgress({ ...latestProgress, statusUnavailable: false }) }
        const running = queue.queue_running.some(item => item[1] === promptId), pending = queue.queue_pending.some(item => item[1] === promptId)
        absentChecks = running || pending ? 0 : absentChecks + 1
        if (absentChecks >= 3) throw new Error('生成任务已从引擎队列消失，且没有完成结果，请复制诊断信息后重试')
        if (pending) report({ progress: 0.1, stage: '等待生成引擎执行' })
        else if (!progressSocket || progressSocket.readyState !== WebSocket.OPEN) report({ progress: 0.1, stage: '引擎正在生成，暂未收到步骤进度' })
        } catch (error) {
          if (!(error instanceof GenerationStatusUnavailable)) throw error
          // A live process with an unresponsive API may still be computing. Ask; do not kill it on a timer.
          if (!queryUnavailable) { queryUnavailable = true; onProgress({ ...latestProgress, statusUnavailable: true }) }
        }
        await wait(1500, signal)
      }
    } catch (error) {
      // A successful /interrupt response only acknowledges a flag. CUDA may never return to read it.
      // Retire our process before releasing the job/GPU lease, including ambiguous submit failures.
      this.recoveryRequired = true
      if (signal.aborted && promptId && this.child?.exitCode === null) await localJson(active.endpoint, '/interrupt', { prompt_id: promptId }, undefined, 1500).catch(() => {})
      try {
        await this.close(); this.recoveryRequired = false
        this.record('info', '生成任务退出后的引擎清理已确认', { jobId, promptId, cancelled: signal.aborted })
      } catch (cleanupError) {
        this.record('error', '生成引擎清理失败，禁止复用当前进程', { jobId, promptId, error, cleanupError })
        throw new GenerationCleanupError(cleanupError)
      }
      throw error
    } finally {
      this.activityListener = undefined
      try { progressSocket?.close() } catch {}
      await rm(jobInput, { recursive: true, force: true }).catch(() => {})
      this.activeJob = undefined
    }
  }

  async close() {
    if (this.shutdown) return this.shutdown
    const child = this.child
    if (!child || child.exitCode !== null || !child.pid) return
    this.shutdown = new Promise<void>((resolveClose, reject) => {
      let finished = false, childClosed = false, treeStopped = false
      const finish = (error?: Error) => {
        if (finished) return
        finished = true; clearTimeout(timer); child.removeListener('close', closed)
        if (error) { this.stoppingChildren.delete(child); reject(error) }
        else { if (this.child === child) this.child = undefined; resolveClose() }
      }
      const complete = () => { if (childClosed && treeStopped) finish() }
      const closed = () => { childClosed = true; complete() }
      const timer = setTimeout(() => finish(new Error('等待自有 ComfyUI 进程退出超时')), 15000)
      child.once('close', closed); this.stoppingChildren.add(child)
      execFile(join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true, timeout: 10000 }, error => {
        if (error && child.exitCode === null) finish(error)
        else { treeStopped = true; complete() }
        // Both the process tree command and the child's close must complete, in either order.
      })
    })
    try { await this.shutdown } finally { this.shutdown = undefined }
  }
}
