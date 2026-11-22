import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { downloadExact } from '../packages/ai/download.ts'
const root = resolve(import.meta.dirname, '..'), manifest = JSON.parse(readFileSync(join(root, 'config/flash-next-files.json'), 'utf8'))
const target = join(root, '.runtime/models/flash-next'), report = join(root, '.data/build/flash-next-download.json')
mkdirSync(target, { recursive: true })
mkdirSync(join(root, '.data/build'), { recursive: true })
const controller = new AbortController(), states = {}, queue = [...manifest.files]
process.on('SIGINT', () => controller.abort())
function save() { writeFileSync(report, JSON.stringify({ updatedAt: new Date().toISOString(), totalBytes: manifest.files.reduce((s, f) => s + f.bytes, 0), states }, null, 2)) }
async function worker() {
  for (let item; (item = queue.shift());) {
    await downloadExact(join(target, item.path), { ...item, name: item.path }, p => { states[item.path] = p; save() }, controller.signal, { attemptsPerSource: 20, record: r => { if (r.event === 'failed') console.log(JSON.stringify(r)) } })
    states[item.path] = { ...states[item.path], phase: 'complete', completedBytes: item.bytes }; save()
    console.log('Verified: ' + item.path)
  }
}
try { await Promise.all([worker(), worker(), worker(), worker()]); console.log('All Flash-Next weights downloaded and SHA-256 verified') }
catch (e) { controller.abort(); console.error(e); process.exitCode = 1 }
