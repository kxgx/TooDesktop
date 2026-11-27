import { mkdirSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { writeFile, rename } from 'node:fs/promises'
import { join } from 'node:path'
import extractZip from 'extract-zip'
import defaultFiles from '../../config/flash-next-files.json' with { type: 'json' }
import engine from '../../config/flash-next-runtime.json' with { type: 'json' }
import { downloadExact, type DownloadOptions } from './download.ts'
import type { InstallProgress } from './installation.ts'

export type FlashNextPaths = { models: string; runtime: string; data: string; logs: string }
export type LlamaModelFiles = { files: { path: string; bytes: number; sha256: string; urls: string[] }[] }
export class FlashNextInstallation {
  readonly totalBytes: number
  constructor(readonly paths: FlashNextPaths, private downloads: DownloadOptions = {}, private files: LlamaModelFiles = defaultFiles, private label = 'Flash-Next') { this.totalBytes = [...files.files, ...engine.files].reduce((sum, file) => sum + file.bytes, 0); mkdirSync(paths.data, { recursive: true }) }
  private get receipt() { return join(this.paths.data, 'installation.json') }
  private stamps() {
    const runtimeFiles = readdirSync(this.paths.runtime).filter(name => /\.(?:exe|dll)$/.test(name)).sort()
    if (!runtimeFiles.includes('llama-server.exe') || !runtimeFiles.some(name => /cuda.*\.dll/.test(name))) throw Error(`${this.label} GPU 引擎文件不完整`)
    return [...this.files.files.map(f => join(this.paths.models, f.path)), ...runtimeFiles.map(name => join(this.paths.runtime, name)), join(this.paths.runtime, '.verified-manifest.json')].map(path => {
      const s = statSync(path); return { path, bytes: s.size, mtime: s.mtimeMs }
    })
  }
  ready() {
    try {
      const receipt = JSON.parse(readFileSync(this.receipt, 'utf8'))
      return receipt.spec === JSON.stringify({ files: this.files, engine }) && JSON.stringify(receipt.stamps) === JSON.stringify(this.stamps()) && readFileSync(join(this.paths.runtime, '.verified-manifest.json'), 'utf8') === JSON.stringify(engine)
    } catch { return false }
  }
  async ensure(progress: InstallProgress, signal: AbortSignal) {
    if (this.ready()) return
    let completed = 0
    for (const f of this.files.files) {
      await downloadExact(join(this.paths.models, f.path), { ...f, name: f.path }, p => progress(p.phase === 'verifying' ? `校验 ${this.label} 文件` : p.phase === 'moving' ? `正在放入 ${this.label} 文件` : `下载 ${this.label} · 国内 ModelScope`, completed + p.completedBytes, this.totalBytes, p), signal, this.downloads)
      completed += f.bytes
    }
    const marker = join(this.paths.runtime, '.verified-manifest.json')
    // An invalid receipt may mean an extracted DLL changed. Rebuild from the
    // hash-verified archives instead of blessing existing files with new stamps.
    {
      mkdirSync(this.paths.runtime, { recursive: true })
      for (const f of engine.files) {
        const archive = join(this.paths.data, 'downloads', f.name)
        await downloadExact(archive, f, p => progress(`下载 ${this.label} 推理引擎`, completed + p.completedBytes, this.totalBytes, p), signal, this.downloads)
        signal.throwIfAborted(); progress(`解压 ${this.label} 推理引擎`, completed, this.totalBytes)
        await extractZip(archive, { dir: this.paths.runtime }); completed += f.bytes
      }
      await writeFile(marker, JSON.stringify(engine))
    }
    signal.throwIfAborted()
    await writeFile(this.receipt + '.tmp', JSON.stringify({ version: 1, verifiedAt: new Date().toISOString(), spec: JSON.stringify({ files: this.files, engine }), stamps: this.stamps() }))
    await rename(this.receipt + '.tmp', this.receipt)
    progress(`${this.label} 已就绪`, this.totalBytes, this.totalBytes)
  }
}
