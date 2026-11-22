// Development preparation: pinned ModelScope artifacts, resumable bounded ranges.
import { existsSync, statSync, mkdirSync, createWriteStream, createReadStream, readFileSync, writeFileSync } from 'node:fs'
import { rename, rm } from 'node:fs/promises'
import { join, dirname, resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { Readable } from 'node:stream'
import { fileDigest, downloadExact } from '../packages/ai/download.ts'
const root = resolve(import.meta.dirname, '..'), family = process.argv.includes('--iq4') ? 'qwen-iq4' : 'flash-next'
const spec = JSON.parse(readFileSync(join(root, `config/${family}-files.json`), 'utf8'))
const signal = new AbortController().signal, states = {}, report = join(root, `.data/build/${family}-download.json`)
mkdirSync(dirname(report), { recursive: true })
const update = () => writeFileSync(report, JSON.stringify({ updatedAt: new Date().toISOString(), totalBytes: spec.files.reduce((s, f) => s + f.bytes, 0), states }, null, 2))
async function download(f) {
  const path = join(root, '.runtime/models', family, f.path), partial = path + '.partial'
  mkdirSync(dirname(path), { recursive: true })
  if (f.bytes < 1024 * 1024) { await downloadExact(path, { ...f, name: f.path }, () => {}, signal); states[f.path] = { phase: 'complete', completedBytes: f.bytes }; update(); return }
  if (existsSync(path) && statSync(path).size === f.bytes && await fileDigest(path, signal) === f.sha256) { states[f.path] = { phase: 'complete', completedBytes: f.bytes }; update(); return }
  let offset = existsSync(partial) ? statSync(partial).size : 0
  if (offset > f.bytes) throw Error('Oversize partial: ' + f.path)
  const start = Date.now(), initial = offset
  while (offset < f.bytes) {
    const chunks = Array.from({ length: Math.min(3, Math.ceil((f.bytes - offset) / (256 * 1024 ** 2))) }, (_, i) => {
      const from = offset + i * 256 * 1024 ** 2, to = Math.min(f.bytes - 1, from + 256 * 1024 ** 2 - 1)
      return { from, to, path: partial + '.range-' + from, downloaded: 0 }
    })
    await Promise.all(chunks.map(async chunk => {
      for (let attempt = 1; attempt <= 12; attempt++) {
        try {
          const response = await fetch(f.urls[0], { headers: { Range: `bytes=${chunk.from}-${chunk.to}`, 'Accept-Encoding': 'identity' }, signal: AbortSignal.timeout(120000) })
          if (response.status !== 206 || response.headers.get('content-range') !== `bytes ${chunk.from}-${chunk.to}/${f.bytes}` || !response.body || new URL(response.url).protocol !== 'https:') { await response.body?.cancel(); throw Error('Invalid range response ' + response.status) }
          const stream = Readable.fromWeb(response.body)
          chunk.downloaded = 0; let last = 0
          stream.on('data', data => {
            chunk.downloaded += data.length
            if (chunk.downloaded > chunk.to - chunk.from + 1) stream.destroy(Error('Oversize range'))
            if (Date.now() - last > 1000) { last = Date.now(); const total = offset + chunks.reduce((s, c) => s + c.downloaded, 0); states[f.path] = { phase: 'downloading', completedBytes: total, totalBytes: f.bytes, bytesPerSecond: (total - initial) * 1000 / (Date.now() - start), source: 'modelscope.cn' }; update() }
          })
          await pipeline(stream, createWriteStream(chunk.path))
          if (statSync(chunk.path).size !== chunk.to - chunk.from + 1) throw Error('Truncated range')
          return
        } catch (error) { if (attempt === 12) throw error; await new Promise(r => setTimeout(r, 1000 * Math.min(attempt, 5))) }
      }
    }))
    for (const chunk of chunks) {
      await pipeline(createReadStream(chunk.path), createWriteStream(partial, { flags: 'a' }))
      offset = statSync(partial).size; await rm(chunk.path)
    }
  }
  states[f.path] = { phase: 'verifying', completedBytes: f.bytes }; update()
  if (await fileDigest(partial, signal) !== f.sha256) throw Error('SHA-256 mismatch: ' + f.path)
  await rename(partial, path); states[f.path] = { phase: 'complete', completedBytes: f.bytes }; update(); console.log('Verified ' + f.path)
}
await Promise.all(spec.files.map(download))
console.log(`All ${family} files complete and SHA-256 verified`)
