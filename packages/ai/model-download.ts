import { existsSync, statSync } from 'node:fs'
import { mkdir, rm, statfs, writeFile } from 'node:fs/promises'
import { join, parse } from 'node:path'
import manifest from '../../config/local-models.json' with { type: 'json' }
import type { TulingDownloadPlan, TulingDownloadRow, TulingDownloadState } from '../contracts/tuling.ts'
import { coreImport } from './core-bridge.ts'
import { downloadExact, type DownloadOptions } from './download.ts'

/** One pinned public file of 本地 mode (config/local-models.json). */
export type LocalModelItem = { id: string; kind: TulingDownloadRow['kind']; file: string; bytes: number; sha256: string; license: string; urls: string[]; archive?: boolean; minVramGb?: number }
export const localModelItems = manifest.items as LocalModelItem[]

/**
 * What 一键下载 gets on this PC (R048): the chat model that fits the GPU memory (same tiers as the model guide), speech
 * recognition, and TA's voice — Qwen3-TTS with a GPU of at least 6 GB, else the small backup voice — and (R060) the
 * image models when the GPU has at least 8 GB: the Qwen-Image-2.1 Turbo denoiser and the Qwen3-VL-8B text encoder in the
 * highest tier that fits, its vision part and the VAE. What is in place already is left out.
 */
export function recommendedDownloads(vramGb: number, ready: Partial<Record<TulingDownloadRow['kind'], boolean>>, items = localModelItems): LocalModelItem[] {
  const out: LocalModelItem[] = []
  if (!ready.llm) {
    const llm = items.filter(i => i.kind === 'llm').sort((a, b) => (b.minVramGb ?? 0) - (a.minVramGb ?? 0)).find(i => vramGb >= (i.minVramGb ?? 0))
    if (llm) out.push(llm)
  }
  if (!ready.asr) out.push(...items.filter(i => i.kind === 'asr'))
  if (vramGb >= 6) { if (!ready.tts) out.push(...items.filter(i => i.kind === 'tts')) }
  else if (!ready.voice) out.push(...items.filter(i => i.kind === 'voice'))
  if (!ready.image && vramGb >= 8) {
    const tier = (prefix: string) => items.filter(i => i.id.startsWith(prefix)).sort((a, b) => (b.minVramGb ?? 0) - (a.minVramGb ?? 0)).find(i => vramGb >= (i.minVramGb ?? 0))
    for (const item of [tier('image-dit-'), tier('image-llm-'), ...items.filter(i => i.id === 'image-vision' || i.id === 'image-vae')]) if (item) out.push(item)
  }
  return out
}

/** GGUFs download straight into their model folder (a .partial until verified); archives into models/.downloads, imported after. */
export const downloadTarget = (modelsDir: string, item: LocalModelItem) => item.archive ? join(modelsDir, '.downloads', item.file) : join(modelsDir, item.kind, item.file)
/** How much of a file is here already: all of it, the resumable part, or nothing. */
function have(path: string, bytes: number) {
  try {
    if (existsSync(path) && statSync(path).size === bytes) return bytes
    return existsSync(path + '.partial') ? Math.min(statSync(path + '.partial').size, bytes) : 0
  } catch { return 0 }
}
const row = (modelsDir: string, item: LocalModelItem): TulingDownloadRow => ({ id: item.id, kind: item.kind, file: item.file, bytes: item.bytes, have: have(downloadTarget(modelsDir, item), item.bytes), license: item.license, source: new URL(item.urls[0]).hostname })

/** Sizes, what is left, and whether the disk holds it (archives need room to extract next to the download). */
export async function planDownloads(modelsDir: string, items: LocalModelItem[]): Promise<TulingDownloadPlan> {
  await mkdir(modelsDir, { recursive: true })
  const rows = items.map(item => row(modelsDir, item))
  const totalBytes = rows.reduce((n, r) => n + r.bytes, 0), remainingBytes = rows.reduce((n, r) => n + r.bytes - r.have, 0)
  const needBytes = remainingBytes + items.filter(i => i.archive).reduce((n, i) => n + Math.ceil(i.bytes * 1.5), 0) + 512 * 1024 ** 2
  const disk = await statfs(modelsDir), freeBytes = disk.bavail * disk.bsize
  return { rows, totalBytes, remainingBytes, needBytes: rows.length ? needBytes : 0, freeBytes, enough: !rows.length || freeBytes >= needBytes, folder: parse(modelsDir).root || modelsDir }
}

/** A failure in words a first-time user can act on (the raw error goes to the diagnostics). */
export function downloadFailure(error: unknown, item: LocalModelItem) {
  const text = error instanceof Error ? error.message : String(error)
  if (/磁盘空间/.test(text) || (error as NodeJS.ErrnoException)?.code === 'ENOSPC') return '磁盘空间不够，清出空间后点「继续下载」'
  // 缺少组件 is a broken installation, not a bad download: retrying cannot fix it, so it must not fall into the 解压 branch.
  if (/缺少[^，。]{0,6}组件|组件[^，。]{0,6}(缺失|不全|损坏)/.test(text)) return '应用缺少必需的组件，这一项没能装好，请重新安装应用后再试'
  if (/解压|压缩包|认不出/.test(text)) return '下载好了但没能解压，点「重试」重新下载这一项'
  // User 11-21 (R048, 「C 只放 GitHub」): these two come only from the official GitHub release; say so plainly, chat still works.
  if (item.urls.every(u => new URL(u).hostname.endsWith('github.com'))) return `${item.kind === 'asr' ? '语音识别' : item.kind === 'voice' ? '备用声音' : '这一项'}暂时下不了（连不上 GitHub），可以先打字聊天；网络好了点「重试」`
  return '网络断了或太慢，已下的部分会保留，点「重试」接着下'
}

/**
 * 一键下载 (R048): one item at a time through downloadExact (too-core resumes from the partial file, retries, checks
 * size and sha256, refuses when the disk is short), then puts each in place — a chat model becomes the one in use,
 * archives go through the core's import like a dragged-in file. Pausing aborts the transfer and keeps the part
 * downloaded; starting again resumes. A failed item does not stop the others (the chat model alone is enough to chat).
 */
export class LocalModelDownloads {
  private controller?: AbortController
  state?: TulingDownloadState
  constructor(private o: { modelsDir: string; extract(archive: string, into: string): Promise<void>; changed(state: TulingDownloadState): void; installed(kinds: Set<TulingDownloadRow['kind']>): Promise<void>; report(error: unknown): void; options?: DownloadOptions }) {}
  get running() { return this.state?.phase === 'running' }
  start(items: LocalModelItem[]) {
    if (this.running || !items.length) return
    const controller = this.controller = new AbortController()
    const rows = items.map(item => ({ ...row(this.o.modelsDir, item), state: 'waiting' as const }))
    this.state = { phase: 'running', rows, totalBytes: rows.reduce((n, r) => n + r.bytes, 0), completedBytes: 0, bytesPerSecond: 0 }
    this.emit()
    void this.run(items, controller.signal)
  }
  pause() { this.controller?.abort(new Error('paused')) }
  private emit() {
    const s = this.state!
    s.completedBytes = s.rows.reduce((n, r) => n + r.have, 0)
    this.o.changed({ ...s, rows: s.rows.map(r => ({ ...r })) })
  }
  private async run(items: LocalModelItem[], signal: AbortSignal) {
    const s = this.state!, installed = new Set<TulingDownloadRow['kind']>()
    let last = 0
    for (const [n, item] of items.entries()) {
      const r = s.rows[n]
      if (signal.aborted) break
      r.state = 'running'; r.error = undefined; this.emit()
      const target = downloadTarget(this.o.modelsDir, item)
      try {
        await downloadExact(target, { urls: item.urls, bytes: item.bytes, sha256: item.sha256, name: item.file }, p => {
          if (p.phase === 'verifying') { r.state = 'verifying'; if (p.completedBytes === item.bytes) r.have = item.bytes }
          else { r.state = 'running'; r.have = p.completedBytes; s.bytesPerSecond = p.bytesPerSecond }
          if (Date.now() - last >= 500 || p.phase === 'verifying') { last = Date.now(); this.emit() }
        }, signal, this.o.options)
        r.have = item.bytes
        if (item.archive) {
          r.state = 'installing'; this.emit()
          const result = await coreImport([target], this.o.modelsDir)
          if (!result.imported.length) throw Error('解压没有成功：' + (result.skipped[0]?.reason ?? ''))
          await rm(target, { force: true })
        } else if (item.kind === 'llm') await writeFile(join(this.o.modelsDir, 'llm', 'selected.json'), JSON.stringify({ file: item.file }))
        r.state = 'done'; installed.add(item.kind)
      } catch (error) {
        if (signal.aborted) { r.state = 'waiting'; r.have = have(target, item.bytes); break }
        r.state = 'failed'; r.error = downloadFailure(error, item); r.have = have(target, item.bytes)
        this.o.report(error)
      }
      s.bytesPerSecond = 0; this.emit()
    }
    // TTS and the image models need all of their files: count them as installed only when every row of theirs is done.
    for (const kind of ['tts', 'image'] as const) if (s.rows.some(r => r.kind === kind && r.state !== 'done')) installed.delete(kind)
    s.phase = signal.aborted ? 'paused' : s.rows.some(r => r.state === 'failed') ? 'failed' : 'done'
    s.bytesPerSecond = 0; this.emit()
    if (installed.size) await this.o.installed(installed).catch(error => this.o.report(error))
  }
}
