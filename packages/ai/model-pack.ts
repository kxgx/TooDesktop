import { createWriteStream } from 'node:fs'
import { mkdir, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { dirname, join, resolve, sep } from 'node:path'
import { Transform, type Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import yauzl, { type Entry } from 'yauzl'
import type { ImportProgress, ModelKind } from './model-import.ts'

/**
 * TooDesktop model packs (TooDesktop-Models-*.zip): a zip laid out like the portable folder, so it can also be
 * unzipped by hand next to TooDesktop.exe.
 *   data/models/<llm|tts|asr|vad|wake|voice>/…   → the models folder (TOO_MODELS_DIR or data\models)
 *   data/generation/models/…                      → local video generation (H3) model files
 *   data/generation/engines/<engine id>/…         → its engine
 *   data/generation/receipts/<profile>.json       → model verification records (never the license acceptance)
 * Everything else in the zip (the readme) is ignored.
 */
const modelKinds: ModelKind[] = ['llm', 'tts', 'asr', 'vad', 'wake', 'voice']
const PACK_MARK = /^data\/(models|generation)\//

type Planned = { entry: Entry; area: 'model' | 'generation'; kind?: ModelKind; rel: string }
export type PackResult = { kinds: ModelKind[]; generation: boolean; files: number; bytes: number }

function open(path: string) {
  return new Promise<yauzl.ZipFile>((yes, no) => yauzl.open(path, { lazyEntries: true, autoClose: false, strictFileNames: false, validateEntrySizes: true }, (error, zip) => error ? no(error) : yes(zip)))
}
function list(zip: yauzl.ZipFile) {
  return new Promise<Entry[]>((yes, no) => {
    const entries: Entry[] = []
    zip.on('error', no); zip.once('end', () => yes(entries))
    zip.on('entry', (entry: Entry) => { entries.push(entry); zip.readEntry() })
    zip.readEntry()
  })
}
const stream = (zip: yauzl.ZipFile, entry: Entry) => new Promise<Readable>((yes, no) => zip.openReadStream(entry, (error, s) => error ? no(error) : yes(s)))
/** The resolved path, only if it stays inside root. */
function inside(root: string, rel: string) {
  const target = resolve(root, ...rel.split('/'))
  if (!target.startsWith(resolve(root) + sep)) throw Error('模型包里有不安全的路径，已停止')
  return target
}

/** True when the zip is a TooDesktop model pack (cheap: reads only the central directory). */
export async function isModelPack(path: string) {
  if (!/\.zip$/i.test(path)) return false
  let zip: yauzl.ZipFile | undefined
  try { zip = await open(path); return (await list(zip)).some(e => PACK_MARK.test(e.fileName)) } catch { return false } finally { zip?.close() }
}

function plan(entries: Entry[]): Planned[] {
  const out: Planned[] = []
  for (const entry of entries) {
    const name = entry.fileName
    if (name.endsWith('/') || !PACK_MARK.test(name)) continue
    if (entry.isEncrypted() || ![0, 8].includes(entry.compressionMethod)) throw Error('模型包格式不对（加密或不支持的压缩方式）')
    const model = /^data\/models\/([^/]+)\/(.+)$/.exec(name)
    if (model) {
      if (!modelKinds.includes(model[1] as ModelKind)) continue
      out.push({ entry, area: 'model', kind: model[1] as ModelKind, rel: model[2] })
      continue
    }
    const generation = /^data\/generation\/((models|engines)\/.+|receipts\/[a-z0-9-]+\.json)$/.exec(name)
    // The H3 license is accepted by the user in the app, never carried in a pack.
    if (generation && !/receipts\/minimax-h3-license\.json$/.test(name)) out.push({ entry, area: 'generation', rel: generation[1] })
  }
  return out
}

/**
 * Put a model pack in place. Chat/voice models: each model folder in the pack replaces that folder (only after
 * the new files are complete); a chat model is added and becomes the one in use. Video generation files are
 * written over the existing ones (each through a .partial file); the engine folder is replaced as a whole.
 */
export async function importModelPack(path: string, o: { modelsDir: string; generationRoot: string }, progress: (p: ImportProgress) => void): Promise<PackResult> {
  const zip = await open(path)
  const name = path.split(/[\\/]/).pop()!
  const stamp = Date.now(), staging = join(o.modelsDir, `.importing-pack-${stamp}`)
  const engineStaging = new Map<string, string>()
  try {
    const items = plan(await list(zip))
    if (!items.length) throw Error('这个压缩包里没有可以导入的模型')
    const total = items.reduce((n, i) => n + i.entry.uncompressedSize, 0)
    let done = 0, last = 0
    const report = (force = false) => { if (force || Date.now() - last > 300) { last = Date.now(); progress({ name, stage: `正在导入模型包（${(done / 1024 ** 3).toFixed(1)} / ${(total / 1024 ** 3).toFixed(1)} GB）`, progress: total ? done / total : 1 }) } }
    report(true)
    for (const item of items) {
      let target: string
      if (item.area === 'model') target = inside(join(staging, item.kind!), item.rel)
      else if (item.rel.startsWith('engines/')) {
        const id = item.rel.split('/')[1], rest = item.rel.split('/').slice(2).join('/')
        if (!engineStaging.has(id)) engineStaging.set(id, join(o.generationRoot, 'engines', `.${id}.pack-${stamp}`))
        target = inside(engineStaging.get(id)!, rest)
      } else target = inside(o.generationRoot, item.rel)
      await mkdir(dirname(target), { recursive: true })
      const counter = new Transform({ transform(chunk, _e, next) { done += chunk.length; report(); next(null, chunk) } })
      await pipeline(await stream(zip, item.entry), counter, createWriteStream(target + '.partial'))
      await rm(target, { force: true }); await rename(target + '.partial', target)
    }
    // Everything arrived intact: swap the new folders in.
    const kinds = [...new Set(items.filter(i => i.area === 'model').map(i => i.kind!))]
    for (const kind of kinds) {
      const dir = join(o.modelsDir, kind), from = join(staging, kind)
      await mkdir(dir, { recursive: true })
      if (kind === 'llm') {
        const ggufs = (await readdir(from)).filter(f => f.toLowerCase().endsWith('.gguf'))
        for (const f of await readdir(from)) { await rm(join(dir, f), { recursive: true, force: true }); await rename(join(from, f), join(dir, f)) }
        if (ggufs.length) {
          const sizes = await Promise.all(ggufs.map(async f => ({ f, size: (await stat(join(dir, f))).size })))
          await writeFile(join(dir, 'selected.json'), JSON.stringify({ file: sizes.sort((a, b) => b.size - a.size)[0].f }))
        }
      } else {
        for (const old of await readdir(dir)) await rm(join(dir, old), { recursive: true, force: true })
        for (const f of await readdir(from)) await rename(join(from, f), join(dir, f))
      }
    }
    for (const [id, from] of engineStaging) {
      const dir = join(o.generationRoot, 'engines', id)
      await rm(dir, { recursive: true, force: true }); await rename(from, dir)
    }
    report(true)
    return { kinds, generation: items.some(i => i.area === 'generation'), files: items.length, bytes: total }
  } catch (error) {
    for (const from of engineStaging.values()) await rm(from, { recursive: true, force: true }).catch(() => {})
    throw (error as NodeJS.ErrnoException)?.code === 'ENOSPC' ? Error('磁盘空间不够，清出空间后再导入模型包') : error
  } finally {
    zip.close()
    await rm(staging, { recursive: true, force: true }).catch(() => {})
  }
}
