// Make the portable package smaller without touching the source assets:
//  1. Built-in videos (演出 / 猜拳 / 图零零对话) are re-encoded to high-quality H.264 into .data/build/media,
//     and their catalogs are rewritten with the new sizes and hashes (the original hash is kept as sourceSha256).
//  2. Large PNGs in the built renderer (out/renderer/assets) become WebP, and references are rewritten.
// Needs ffmpeg with libx264 + libwebp (TOO_FFMPEG=path, or ffmpeg on PATH). Results are cached by source hash.
import { createHash } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { copyFileSync, createReadStream, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { cpus } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'

const root = resolve(import.meta.dirname, '..')
const out = join(root, '.data/build/media')
const cache = join(root, '.data/build/media-cache')
const ffmpeg = process.env.TOO_FFMPEG || 'ffmpeg'
// Visually indistinguishable on this content (SSIM ≈ 0.992–0.994 against the masters), roughly 6–8× smaller.
const VIDEO = ['-c:v', 'libx264', '-preset', 'veryslow', '-crf', '23', '-profile:v', 'high', '-pix_fmt', 'yuv420p']
const VIDEO_KEY = 'x264-veryslow-crf23-v1'
const IMAGE_MIN = 256 * 1024

if (spawnSync(ffmpeg, ['-hide_banner', '-version']).status !== 0) throw Error(`找不到 ffmpeg（${ffmpeg}）。请安装 ffmpeg 或设置 TOO_FFMPEG。`)

const sha = path => new Promise((ok, fail) => { const h = createHash('sha256'); createReadStream(path).on('data', d => h.update(d)).on('end', () => ok(h.digest('hex'))).on('error', fail) })
const run = args => new Promise((ok, fail) => { const p = spawn(ffmpeg, ['-hide_banner', '-loglevel', 'error', '-y', ...args], { stdio: ['ignore', 'ignore', 'pipe'] }); let err = ''; p.stderr.on('data', d => err += d); p.on('close', code => code === 0 ? ok() : fail(Error(`ffmpeg 失败：${err.trim().slice(-400)}`))) })
const files = dir => readdirSync(dir, { recursive: true, withFileTypes: true }).filter(e => e.isFile()).map(e => relative(dir, join(e.parentPath, e.name)).replaceAll('\\', '/'))
const json = path => JSON.parse(readFileSync(path, 'utf8'))
const save = (path, value) => writeFileSync(path, JSON.stringify(value, null, 2) + '\n')

// Re-encode one video (cached). Keeps the original when re-encoding would not save at least 15%.
async function compact(source, target) {
  const key = await sha(source), cached = join(cache, `${key}-${VIDEO_KEY}.mp4`)
  if (!existsSync(cached)) {
    const tmp = cached + '.part.mp4'
    await run(['-i', source, '-map', '0', ...VIDEO, '-c:a', 'copy', '-movflags', '+faststart', tmp])
    if (statSync(tmp).size > statSync(source).size * 0.85) { rmSync(tmp); copyFileSync(source, cached) } else renameSync(tmp, cached)
  }
  mkdirSync(dirname(target), { recursive: true }); copyFileSync(cached, target)
  return { source: key, sha256: await sha(target), bytes: statSync(target).size }
}

async function pool(items, limit, fn, label) {
  let next = 0, done = 0
  await Promise.all(Array.from({ length: limit }, async () => { while (next < items.length) { const i = next++; await fn(items[i]); if (++done % 20 === 0 || done === items.length) console.log(`  ${label} ${done}/${items.length}`) } }))
}

async function media() {
  rmSync(out, { recursive: true, force: true }); mkdirSync(cache, { recursive: true })
  const dirs = ['builtin-events', 'music', 'rps-game', 'tuling-chat']
  const jobs = [], results = new Map()
  for (const d of dirs) for (const f of files(join(root, 'resources', d))) {
    const src = join(root, 'resources', d, f), dst = join(out, d, f)
    if (/\.mp4$/i.test(f)) jobs.push({ src, dst, id: `${d}/${f}` })
    else { mkdirSync(dirname(dst), { recursive: true }); copyFileSync(src, dst) }
  }
  await pool(jobs, Math.max(2, Math.min(6, Math.floor(cpus().length / 8))), async j => results.set(j.id, await compact(j.src, j.dst)), '视频')

  // 图零零's videos are not part of the open-source repository: without them the catalogs ship as they are and the app
  // skips the built-in content (main/index.ts).
  const withMedia = (dir, list) => list.length > 0 && results.has(`${dir}/${list[0].file}`)
  // 演出: new release name (installed copies are refreshed in place, keeping their asset ids).
  const events = json(join(out, 'builtin-events/catalog.json')), byOld = new Map()
  for (const m of withMedia('builtin-events', events.media) ? events.media : []) {
    const r = results.get(`builtin-events/${m.file}`)
    if (r.source !== m.sha256) throw Error('内置视频与目录不一致：' + m.file)
    if (r.sha256 !== m.sha256) { byOld.set(m.sha256, r.sha256); m.sourceSha256 = m.sha256; m.sha256 = r.sha256; m.bytes = r.bytes }
  }
  if (byOld.size) events.release = /^final-\d{8}$/.test(events.release) ? events.release + '-c' : events.release + 'c'
  save(join(out, 'builtin-events/catalog.json'), events)
  const music = json(join(out, 'music/catalog.json'))
  music.release = events.release
  for (const v of music.videos) v.sha256 = byOld.get(v.sha256) || v.sha256
  save(join(out, 'music/catalog.json'), music)

  const rps = json(join(out, 'rps-game/catalog.json'))
  for (const m of withMedia('rps-game', rps.media) ? rps.media : []) {
    const r = results.get(`rps-game/${m.file}`)
    if (r.source !== m.sha256) throw Error('猜拳视频与目录不一致：' + m.file)
    m.sha256 = r.sha256; m.bytes = r.bytes
  }
  save(join(out, 'rps-game/catalog.json'), rps)

  const before = jobs.reduce((n, j) => n + statSync(j.src).size, 0), after = jobs.reduce((n, j) => n + statSync(j.dst).size, 0)
  console.log(`视频：${jobs.length} 个，${(before / 2 ** 20).toFixed(0)} MB → ${(after / 2 ** 20).toFixed(0)} MB（目录版本 ${events.release}）`)
}

async function images() {
  const dir = join(root, 'out/renderer/assets')
  if (!existsSync(dir)) throw Error('请先构建界面（out/renderer 不存在）')
  const pngs = readdirSync(dir).filter(f => /\.png$/i.test(f) && statSync(join(dir, f)).size >= IMAGE_MIN)
  if (!pngs.length) return console.log('图片：没有需要转换的大 PNG')
  let before = 0, after = 0
  await pool(pngs, 8, async f => {
    const src = join(dir, f), dst = src.replace(/\.png$/i, '.webp')
    before += statSync(src).size
    await run(['-i', src, '-c:v', 'libwebp', '-quality', '90', '-compression_level', '6', dst])
    after += statSync(dst).size
  }, '图片')
  const refs = files(join(root, 'out/renderer')).filter(f => /\.(js|css|html)$/.test(f))
  for (const r of refs) {
    const p = join(root, 'out/renderer', r); let text = readFileSync(p, 'utf8'), changed = false
    for (const f of pngs) if (text.includes(f)) { text = text.replaceAll(f, f.replace(/\.png$/i, '.webp')); changed = true }
    if (changed) writeFileSync(p, text)
  }
  for (const f of pngs) rmSync(join(dir, f))
  const left = refs.some(r => pngs.some(f => readFileSync(join(root, 'out/renderer', r), 'utf8').includes(f)))
  if (left) throw Error('仍有引用指向已转换的 PNG')
  console.log(`图片：${pngs.length} 张，${(before / 2 ** 20).toFixed(0)} MB → ${(after / 2 ** 20).toFixed(0)} MB`)
}

const only = process.argv[2]
if (!only || only === 'media') await media()
if (!only || only === 'images') await images()
