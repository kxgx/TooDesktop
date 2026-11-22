import { createHash } from 'node:crypto'
import { spawn, execFile } from 'node:child_process'
import { createReadStream, createWriteStream, existsSync, mkdirSync, readFileSync, statSync } from 'node:fs'
import { appendFile, readFile, rename, rm, statfs, writeFile } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import extractZip from 'extract-zip'
import { z } from 'zod'
import { childEnvironment } from '../integrations/local-model.ts'

const identifier = z.string().regex(/^[a-z0-9][a-z0-9._-]{0,79}$/i)
const relativeFile = z.string().min(1).max(300).refine(value => !isAbsolute(value) && !value.split(/[\\/]/).includes('..'), '运行时路径必须位于引擎目录内')
const download = z.object({
  fileName: z.string().regex(/^[a-zA-Z0-9._-]+$/), bytes: z.number().int().positive(), sha256: z.string().regex(/^[a-f0-9]{64}$/).optional(),
  urls: z.array(z.string().url().startsWith('https://')).min(1).max(5)
}).strict()
export const h3RuntimeCatalogSchema = z.object({
  schemaVersion: z.literal(1), id: identifier, name: z.string().min(1).max(120), version: z.string().min(1).max(50), platform: z.literal('win32-x64-nvidia'),
  archive: download.extend({ chunks: z.array(z.object({ offset: z.number().int().min(0), bytes: z.number().int().positive(), sha256: z.string().regex(/^[a-f0-9]{64}$/) }).strict()).min(1).max(20) }).strict(),
  core: download.extend({ directory: z.string().regex(/^[a-zA-Z0-9._-]+$/) }).strict(),
  python: relativeFile, uv: relativeFile, main: relativeFile, packageId: identifier,
  pythonIndexes: z.array(z.string().url().startsWith('https://')).min(1).max(5)
}).strict().superRefine((catalog, context) => {
  let offset = 0
  for (const chunk of catalog.archive.chunks) {
    if (chunk.offset !== offset) context.addIssue({ code: 'custom', message: '运行时校验分片必须连续且从 0 开始' })
    offset += chunk.bytes
  }
  if (offset !== catalog.archive.bytes) context.addIssue({ code: 'custom', message: '运行时校验分片大小与归档不一致' })
})

export type H3RuntimeCatalog = z.infer<typeof h3RuntimeCatalogSchema>
export type H3RuntimeInstallStage = 'checking' | 'downloading-runtime' | 'verifying-runtime' | 'extracting-runtime' | 'downloading-core' | 'verifying-core' | 'installing-dependencies' | 'validating' | 'complete'
export type H3RuntimeInstallProgress = { stage: H3RuntimeInstallStage; detail: string; completedBytes: number; totalBytes: number; source?: string }
type EngineReceipt = { schemaVersion: 1; engineId: string; version: string; installedAt: string; archive: { bytes: number; chunks: { offset: number; bytes: number; sha256: string }[] }; core: { bytes: number; sha256: string } }

function within(root: string, path: string) {
  const result = resolve(root, path), relation = relative(resolve(root), result)
  if (!relation || (!relation.startsWith('..') && !isAbsolute(relation))) return result
  throw new Error('运行时文件路径超出安装目录')
}

async function sha256(path: string, start = 0, end?: number, signal?: AbortSignal) {
  const hash = createHash('sha256'), stream = createReadStream(path, { start, ...(end === undefined ? {} : { end }) })
  const abort = () => stream.destroy(signal?.reason instanceof Error ? signal.reason : new Error('安装已取消'))
  signal?.addEventListener('abort', abort, { once: true })
  try { for await (const chunk of stream) hash.update(chunk); return hash.digest('hex') }
  finally { signal?.removeEventListener('abort', abort) }
}

function cleanNetworkEnvironment() {
  const environment = childEnvironment()
  for (const key of Object.keys(environment)) if (key.toLowerCase().includes('proxy')) delete environment[key]
  environment.NO_PROXY = '*'
  environment.PIP_DISABLE_PIP_VERSION_CHECK = '1'
  environment.UV_NO_PROGRESS = '1'
  return environment
}

async function runProcess(executable: string, args: string[], options: { cwd: string; signal: AbortSignal; logPath: string }) {
  await appendFile(options.logPath, `\n> ${basename(executable)} ${args.join(' ')}\n`, 'utf8')
  return new Promise<void>((resolveRun, reject) => {
    const child = spawn(executable, args, { cwd: options.cwd, windowsHide: true, env: cleanNetworkEnvironment(), stdio: ['ignore', 'pipe', 'pipe'] })
    const log = createWriteStream(options.logPath, { flags: 'a' })
    let tail = ''
    const observe = (chunk: Buffer) => { tail = (tail + chunk.toString('utf8')).slice(-12000) }
    child.stdout?.on('data', observe); child.stderr?.on('data', observe)
    child.stdout?.pipe(log, { end: false }); child.stderr?.pipe(log, { end: false })
    const abort = () => {
      if (!child.pid) return
      execFile(join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true }, () => {})
    }
    options.signal.addEventListener('abort', abort, { once: true })
    child.once('error', error => { options.signal.removeEventListener('abort', abort); log.end(); reject(error) })
    child.once('close', code => {
      options.signal.removeEventListener('abort', abort); log.end()
      if (options.signal.aborted) reject(options.signal.reason)
      else if (code === 0) resolveRun()
      else reject(new Error(`${basename(executable)} 执行失败（${code}）\n${tail.slice(-3000)}`))
    })
  })
}

export class H3RuntimeInstaller {
  readonly catalog: H3RuntimeCatalog
  readonly downloadsRoot: string
  private installing = false
  constructor(private generationRoot: string, catalog: unknown, private fetcher: typeof fetch = fetch, private extractorPath?: string) {
    this.catalog = h3RuntimeCatalogSchema.parse(catalog)
    this.downloadsRoot = join(generationRoot, 'downloads')
    mkdirSync(this.downloadsRoot, { recursive: true }); mkdirSync(join(generationRoot, 'engines'), { recursive: true }); mkdirSync(join(generationRoot, 'logs'), { recursive: true })
  }

  get engineRoot() { return join(this.generationRoot, 'engines', this.catalog.id) }
  private receiptPath() { return join(this.engineRoot, 'runtime-receipt.json') }

  async status() {
    let ready = false
    try {
      const receipt = JSON.parse(await readFile(this.receiptPath(), 'utf8')) as EngineReceipt
      ready = receipt.schemaVersion === 1 && receipt.engineId === this.catalog.id && receipt.version === this.catalog.version && existsSync(within(this.engineRoot, this.catalog.python)) && existsSync(within(this.engineRoot, this.catalog.main))
    } catch {}
    const archivePartial = join(this.downloadsRoot, `${this.catalog.archive.fileName}.partial`)
    const corePartial = join(this.downloadsRoot, `${this.catalog.core.fileName}.partial`)
    const installedBytes = ready ? this.catalog.archive.bytes + this.catalog.core.bytes : (existsSync(archivePartial) ? Math.min(statSync(archivePartial).size, this.catalog.archive.bytes) : 0) + (existsSync(corePartial) ? Math.min(statSync(corePartial).size, this.catalog.core.bytes) : 0)
    return { ready, installing: this.installing, engineId: this.catalog.id, name: this.catalog.name, version: this.catalog.version, installedBytes, totalBytes: this.catalog.archive.bytes + this.catalog.core.bytes }
  }

  private async downloadExact(item: z.infer<typeof download>, stage: H3RuntimeInstallStage, detail: string, completedBefore: number, totalBytes: number, onProgress: (progress: H3RuntimeInstallProgress) => void, signal: AbortSignal) {
    const target = join(this.downloadsRoot, item.fileName), partial = `${target}.partial`
    if (existsSync(target) && statSync(target).size === item.bytes && (!item.sha256 || await sha256(target, 0, undefined, signal) === item.sha256)) return target
    let lastError: unknown
    for (const source of item.urls) {
      try {
        let offset = existsSync(partial) ? Math.min(statSync(partial).size, item.bytes) : 0
        if (offset === item.bytes) break
        onProgress({ stage, detail, completedBytes: completedBefore + offset, totalBytes, source })
        const response = await this.fetcher(source, { headers: { Range: `bytes=${offset}-${item.bytes - 1}` }, redirect: 'follow', signal })
        if (!response.ok || !response.body) throw new Error(`HTTP ${response.status}`)
        if (response.status !== 206) {
          if (offset) { await rm(partial, { force: true }); offset = 0 }
          if (response.status !== 200) throw new Error('下载源不支持断点续传')
        }
        const file = createWriteStream(partial, { flags: offset ? 'a' : 'w' })
        let completed = offset, lastReport = 0
        const body = Readable.fromWeb(response.body as import('node:stream/web').ReadableStream<Uint8Array>)
        body.on('data', (chunk: Buffer) => {
          completed += chunk.length
          if (Date.now() - lastReport > 400) { lastReport = Date.now(); onProgress({ stage, detail, completedBytes: completedBefore + completed, totalBytes, source }) }
        })
        await pipeline(body, file, { signal })
        if (!existsSync(partial) || statSync(partial).size !== item.bytes) throw new Error(`文件大小不符，应为 ${item.bytes} 字节`)
        lastError = undefined; break
      } catch (error) { lastError = error; if (signal.aborted) throw error }
    }
    if (lastError) throw new Error(`无法下载 ${item.fileName}：${lastError instanceof Error ? lastError.message : String(lastError)}`)
    if (!existsSync(partial) || statSync(partial).size !== item.bytes) throw new Error(`${item.fileName} 下载不完整`)
    if (item.sha256 && await sha256(partial, 0, undefined, signal) !== item.sha256) { await rm(partial, { force: true }); throw new Error(`${item.fileName} SHA-256 校验失败`) }
    await rm(target, { force: true }); await rename(partial, target)
    return target
  }

  private async verifyArchive(path: string, onProgress: (progress: H3RuntimeInstallProgress) => void, totalBytes: number, signal: AbortSignal) {
    for (let index = 0; index < this.catalog.archive.chunks.length; index++) {
      const chunk = this.catalog.archive.chunks[index]
      onProgress({ stage: 'verifying-runtime', detail: `校验运行时分片 ${index + 1}/${this.catalog.archive.chunks.length}`, completedBytes: chunk.offset, totalBytes })
      const actual = await sha256(path, chunk.offset, chunk.offset + chunk.bytes - 1, signal)
      if (actual !== chunk.sha256) { await rm(path, { force: true }); throw new Error(`ComfyUI 运行时第 ${index + 1} 个分片 SHA-256 校验失败`) }
    }
  }

  async install(onProgress: (progress: H3RuntimeInstallProgress) => void = () => {}, signal: AbortSignal = new AbortController().signal) {
    if (this.installing) throw new Error('ComfyUI 运行时正在安装')
    this.installing = true
    const totalBytes = this.catalog.archive.bytes + this.catalog.core.bytes
    const staging = join(this.generationRoot, 'engines', `.${this.catalog.id}.staging`), logPath = join(this.generationRoot, 'logs', 'h3-runtime-install.log')
    try {
      if ((await this.status()).ready) return this.status()
      onProgress({ stage: 'checking', detail: '检查磁盘空间与已有文件', completedBytes: 0, totalBytes })
      const disk = await statfs(this.generationRoot)
      if (disk.bavail * disk.bsize < 12 * 1024 ** 3) throw new Error('安装 ComfyUI 运行时至少需要 12 GiB 可用空间')
      const archive = await this.downloadExact(this.catalog.archive, 'downloading-runtime', '下载 ComfyUI CUDA 运行时', 0, totalBytes, onProgress, signal)
      await this.verifyArchive(archive, onProgress, totalBytes, signal)
      const core = await this.downloadExact(this.catalog.core, 'downloading-core', '下载 ComfyUI 0.34.0 核心', this.catalog.archive.bytes, totalBytes, onProgress, signal)
      onProgress({ stage: 'verifying-core', detail: '校验 ComfyUI 核心', completedBytes: totalBytes, totalBytes })
      if (await sha256(core, 0, undefined, signal) !== this.catalog.core.sha256) { await rm(core, { force: true }); throw new Error('ComfyUI 核心 SHA-256 校验失败') }

      await rm(staging, { recursive: true, force: true }); mkdirSync(staging, { recursive: true })
      onProgress({ stage: 'extracting-runtime', detail: '解压独立 CUDA 运行时', completedBytes: totalBytes, totalBytes })
      if (!this.extractorPath || !existsSync(this.extractorPath)) throw new Error('TooDesktop 原生 7z 解压器不可用')
      await runProcess(this.extractorPath, ['--extract-7z', archive, staging], { cwd: staging, signal, logPath })
      for (const required of [this.catalog.python, this.catalog.uv, this.catalog.main]) if (!existsSync(within(staging, required))) throw new Error(`官方运行时归档缺少 ${required}`)

      const oldCore = within(staging, dirname(this.catalog.main)), coreExtract = join(staging, '.core-extract')
      await rm(oldCore, { recursive: true, force: true }); await rm(coreExtract, { recursive: true, force: true }); mkdirSync(coreExtract, { recursive: true })
      await extractZip(core, { dir: coreExtract })
      const extractedCore = join(coreExtract, this.catalog.core.directory)
      if (!existsSync(join(extractedCore, 'main.py')) || !existsSync(join(extractedCore, 'comfy_extras', 'nodes_minimax_h3.py'))) throw new Error('ComfyUI 0.34.0 核心不含原生 MiniMax H3 节点')
      await rename(extractedCore, oldCore); await rm(coreExtract, { recursive: true, force: true })

      const python = within(staging, this.catalog.python), uv = within(staging, this.catalog.uv), requirements = join(oldCore, 'requirements.txt')
      let dependencyError: unknown
      for (const index of this.catalog.pythonIndexes) {
        signal.throwIfAborted()
        onProgress({ stage: 'installing-dependencies', detail: `更新 H3 依赖 · ${new URL(index).hostname}`, completedBytes: totalBytes, totalBytes, source: index })
        try {
          await runProcess(uv, ['pip', 'install', '--python', python, '--index-url', index, '--requirements', requirements], { cwd: staging, signal, logPath })
          dependencyError = undefined; break
        } catch (error) { dependencyError = error }
      }
      if (dependencyError) throw new Error(`无法安装 ComfyUI 0.34.0 依赖：${dependencyError instanceof Error ? dependencyError.message : String(dependencyError)}`)

      onProgress({ stage: 'validating', detail: '验证 CUDA、PyTorch 与 H3 原生节点', completedBytes: totalBytes, totalBytes })
      const validation = "import sys,torch;sys.path.insert(0,'.');import comfy_extras.nodes_minimax_h3;assert torch.cuda.is_available(),'CUDA unavailable';print(torch.__version__,torch.cuda.get_device_name(0))"
      await runProcess(python, ['-s', '-c', validation], { cwd: oldCore, signal, logPath })
      const engine = { schemaVersion: 1, id: this.catalog.id, name: this.catalog.name, version: this.catalog.version, kind: 'comfyui', python: this.catalog.python, main: this.catalog.main }
      const receipt: EngineReceipt = { schemaVersion: 1, engineId: this.catalog.id, version: this.catalog.version, installedAt: new Date().toISOString(), archive: { bytes: this.catalog.archive.bytes, chunks: this.catalog.archive.chunks }, core: { bytes: this.catalog.core.bytes, sha256: this.catalog.core.sha256! } }
      await writeFile(join(staging, 'engine.json'), JSON.stringify(engine, null, 2), { flag: 'w' })
      await writeFile(join(staging, 'runtime-receipt.json'), JSON.stringify(receipt, null, 2), { flag: 'w' })
      await rm(this.engineRoot, { recursive: true, force: true }); await rename(staging, this.engineRoot)
      await rm(archive, { force: true }); await rm(core, { force: true })
      onProgress({ stage: 'complete', detail: 'ComfyUI H3 运行时已安装', completedBytes: totalBytes, totalBytes })
      return this.status()
    } catch (error) {
      await rm(staging, { recursive: true, force: true }).catch(() => {})
      throw error
    } finally { this.installing = false }
  }
}
