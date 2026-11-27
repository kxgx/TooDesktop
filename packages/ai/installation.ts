import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, statSync } from 'node:fs'
import { writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { downloadExact, type DownloadOptions, type DownloadProgress } from './download.ts'
import extractZip from 'extract-zip'
import modelConfig from '../../config/models.json' with { type: 'json' }
import runtimeConfig from '../../config/runtimes.json' with { type: 'json' }
import modelManifest from '../../config/qwen3.8-manifest.json' with { type: 'json' }
import type { LocalModelRuntime } from '../integrations/local-model.ts'

export type InstallProgress = (stage: string, completed: number, total: number, download?:DownloadProgress) => void
const transferStage=(p:DownloadProgress)=>({connecting:'正在连接下载源',downloading:'正在下载',retrying:'连接中断，正在重试',verifying:'正在校验文件',moving:'正在放入'}[p.phase])+` · ${p.file}`

export class LocalAIInstallation {
  private receipt: string
  readonly totalBytes = runtimeConfig.ollama.bytes + modelManifest.config.size + modelManifest.layers.reduce((sum, item) => sum + item.size, 0)
  constructor(private root: string, private runtime: LocalModelRuntime, private downloads:DownloadOptions={}) { mkdirSync(root, { recursive: true }); this.receipt = join(root, 'installation.json') }
  private artifacts() { return [modelManifest.config, ...modelManifest.layers].map(item => ({ path: join(this.runtime.paths.models, 'blobs', item.digest.replace(':', '-')), bytes: item.size, hash: item.digest.slice(7) })) }
  private manifestPath() { return join(this.runtime.paths.models, 'manifests', 'registry.ollama.ai', 'library', 'qwen3.8', '27b') }
  private stamps() { return [join(this.runtime.paths.runtime, 'ollama.exe'), join(this.runtime.paths.runtime, '.verified-sha256'), this.manifestPath(), ...this.artifacts().map(item => item.path)].map(path => { const stat = statSync(path); return { path, bytes: stat.size, mtime: stat.mtimeMs } }) }
  ready() {
    try { return JSON.stringify(JSON.parse(readFileSync(this.receipt, 'utf8')).stamps) === JSON.stringify(this.stamps()) && readFileSync(join(this.runtime.paths.runtime, '.verified-sha256'), 'utf8').trim() === runtimeConfig.ollama.sha256 && createHash('sha256').update(readFileSync(this.manifestPath())).digest('hex') === modelConfig.language.digest }
    catch { return false }
  }
  async ensure(progress: InstallProgress, signal: AbortSignal) {
    if (this.ready()) return
    signal.throwIfAborted()
    progress('正在检查本地模型文件',0,this.totalBytes)
    const spec = runtimeConfig.ollama, paths = this.runtime.paths
    const marker = join(paths.runtime, '.verified-sha256')
    if (!existsSync(join(paths.runtime, 'ollama.exe')) || !existsSync(marker) || readFileSync(marker, 'utf8').trim() !== spec.sha256) {
      const archive = join(this.root, 'downloads', spec.archive)
      await downloadExact(archive,{name:'Ollama 运行引擎',urls:[...spec.mirrors,spec.url],bytes:spec.bytes,sha256:spec.sha256},p=>progress(transferStage(p),p.completedBytes,this.totalBytes,p),signal,this.downloads)
      progress('解压本地理解引擎', spec.bytes, this.totalBytes)
      await this.runtime.stop()
      mkdirSync(paths.runtime, { recursive: true })
      await extractZip(archive, { dir: paths.runtime })
      signal.throwIfAborted()
      if (!existsSync(join(paths.runtime, 'ollama.exe'))) throw new Error('本地理解引擎缺少启动程序')
      await writeFile(marker, spec.sha256)
    }
    let completed = spec.bytes
    for (const item of this.artifacts()) {
      progress('校验 / 下载 Qwen3.8', completed, this.totalBytes)
      await downloadExact(item.path,{name:item.bytes>1_000_000_000?'Qwen3.8 模型权重':item.bytes>100_000_000?'Qwen3.8 视觉组件':'Qwen3.8 配置文件',urls:[`https://registry.ollama.ai/v2/library/qwen3.8/blobs/sha256:${item.hash}`],bytes:item.bytes,sha256:item.hash},p=>progress(transferStage(p),completed+p.completedBytes,this.totalBytes,p),signal,this.downloads)
      completed += item.bytes
    }
    const manifest = JSON.stringify(modelManifest)
    if (createHash('sha256').update(manifest).digest('hex') !== modelConfig.language.digest) throw new Error('内置 Qwen 清单与锁定版本不一致')
    const path = this.manifestPath(); mkdirSync(dirname(path), { recursive: true }); await writeFile(path, manifest)
    signal.throwIfAborted()
    await writeFile(this.receipt, JSON.stringify({ version: 1, verifiedAt: new Date().toISOString(), digest: modelConfig.language.digest, stamps: this.stamps() }))
    progress('Qwen3.8 已就绪', this.totalBytes, this.totalBytes)
  }
}
