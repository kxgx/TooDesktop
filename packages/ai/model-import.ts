import { createReadStream, createWriteStream, existsSync, readFileSync } from 'node:fs'
import { mkdir, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { Transform } from 'node:stream'

export type ModelKind = 'llm' | 'tts' | 'asr' | 'vad' | 'wake' | 'voice' | 'image'
export type ImportProgress = { name: string; stage: string; progress: number }
export type ImportResult = { imported: { name: string; kind: ModelKind }[]; skipped: { name: string; reason: string }[] }

const kindNames: Record<ModelKind, string> = { llm: '对话模型', tts: '图零零的声音', asr: '听懂你说话', vad: '判断说完', wake: '唤醒词', voice: '备用声音', image: '生图模型' }

/**
 * What a downloaded file is, from its name (the files are the official releases the model guide links to).
 * Archives (.tar.bz2 / .tar.gz / .zip) are extracted by the bundled core through the extract callback (Windows'
 * own tar has no bzip2); everything else is copied.
 */
export function classifyModel(path: string, isDirectory: boolean): { kind: ModelKind; extract: boolean } | { reason: string } {
  const name = basename(path).toLowerCase()
  const archive = /\.(tar\.bz2|tar\.gz|tgz|zip)$/.test(name)
  // R060 本地生图: Qwen-Image-2.1, its Qwen3-VL text encoder and vision part, and its VAE all go to models/image.
  if (/\.(gguf|safetensors)$/.test(name) && (/qwen[-_]?image|qwen3[-_]?vl/.test(name) || name.includes('mmproj') && !name.includes('tts'))) return { kind: 'image', extract: false }
  if (name.endsWith('.gguf')) {
    if (name.includes('qwen3-tts')) return { kind: 'tts', extract: false }
    if (name.includes('mmproj')) return { reason: '这是图片理解用的附加文件，聊天不需要' }
    return { kind: 'llm', extract: false }
  }
  if (name === 'silero_vad.onnx') return { kind: 'vad', extract: false }
  if (!archive && !isDirectory) return { reason: '认不出这个文件。请放“设置 → 模型”里列出的文件' }
  if (/fun-?asr/.test(name)) return /int8/.test(name) ? { reason: '这是 int8 版本，很多电脑上识别不出文字，请下载不带 int8 的版本' } : { kind: 'asr', extract: archive }
  if (name.includes('kws')) return { kind: 'wake', extract: archive }
  if (/melo|vits/.test(name)) return { kind: 'voice', extract: archive }
  if (name.includes('silero')) return { kind: 'vad', extract: archive }
  return { reason: '认不出这个压缩包。请放“设置 → 模型”里列出的文件' }
}

/** Copy one file with progress; written as .partial and renamed at the end so a half copy is never "ready". */
async function copyWithProgress(from: string, to: string, progress: (done: number, total: number) => void) {
  const total = (await stat(from)).size
  let done = 0, last = 0
  const counter = new Transform({ transform(chunk, _enc, next) { done += chunk.length; if (Date.now() - last > 300) { last = Date.now(); progress(done, total) } next(null, chunk) } })
  await pipeline(createReadStream(from, { highWaterMark: 4 << 20 }), counter, createWriteStream(to + '.partial'))
  await rm(to, { force: true }); await rename(to + '.partial', to)
  progress(total, total)
}

async function copyDirectory(from: string, to: string) {
  await mkdir(to, { recursive: true })
  for (const entry of await readdir(from, { withFileTypes: true })) {
    if (entry.isDirectory()) await copyDirectory(join(from, entry.name), join(to, entry.name))
    else await copyWithProgress(join(from, entry.name), join(to, entry.name), () => {})
  }
}


/**
 * Put the user's downloaded model files where TooDesktop looks for them. Archives replace that model's folder
 * (only after they extracted fine); a chat model becomes the one in use (models/llm/selected.json), other GGUFs
 * in that folder are left alone.
 */
export async function importModels(paths: string[], modelsDir: string, progress: (p: ImportProgress) => void, extract: (archive: string, into: string) => Promise<void>): Promise<ImportResult> {
  const result: ImportResult = { imported: [], skipped: [] }
  for (const path of paths) {
    const name = basename(path)
    let info: Awaited<ReturnType<typeof stat>>
    try { info = await stat(path) } catch { result.skipped.push({ name, reason: '文件不存在或打不开' }); continue }
    const kind = classifyModel(path, info.isDirectory())
    if ('reason' in kind) { result.skipped.push({ name, reason: kind.reason }); continue }
    const dir = join(modelsDir, kind.kind)
    await mkdir(dir, { recursive: true })
    const label = kindNames[kind.kind]
    try {
      if (kind.extract || info.isDirectory()) {
        const staging = join(modelsDir, `.importing-${kind.kind}-${Date.now()}`)
        await mkdir(staging, { recursive: true })
        try {
          progress({ name, stage: `正在解压：${label}`, progress: 0 })
          if (info.isDirectory()) await copyDirectory(path, join(staging, name))
          else await extract(path, staging)
          // Replace this model's folder only now that the new files are complete.
          for (const old of await readdir(dir)) await rm(join(dir, old), { recursive: true, force: true })
          for (const entry of await readdir(staging)) await rename(join(staging, entry), join(dir, entry))
        } finally { await rm(staging, { recursive: true, force: true }) }
      } else {
        const target = join(dir, name)
        await copyWithProgress(path, target, (done, total) => progress({ name, stage: `正在放入：${label}（${(done / 1024 ** 3).toFixed(1)} / ${(total / 1024 ** 3).toFixed(1)} GB）`, progress: total ? done / total : 1 }))
        if (kind.kind === 'llm') await writeFile(join(dir, 'selected.json'), JSON.stringify({ file: name }))
      }
      result.imported.push({ name, kind: kind.kind })
    } catch (error) {
      result.skipped.push({ name, reason: error instanceof Error && /[\u4e00-\u9fff]/.test(error.message) ? error.message : (error as NodeJS.ErrnoException)?.code === 'ENOSPC' ? '磁盘空间不够，清出空间后再试' : '没能放进去：文件可能不完整，或正被其他程序占用' })
    }
  }
  return result
}

/** The chat model in use: the one imported last (selected.json), else the largest .gguf in models/llm. */
export function selectedChatModel(dir: string, files: string[]) {
  try {
    const chosen = JSON.parse(readFileSync(join(dir, 'selected.json'), 'utf8')).file
    if (typeof chosen === 'string' && files.includes(chosen) && existsSync(join(dir, chosen))) return chosen
  } catch { /* none chosen */ }
  return undefined
}
