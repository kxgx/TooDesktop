import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, test } from 'vitest'
import { LlamaProcess } from '../packages/ai/llama-process.ts'

/**
 * R043: a stand-in for llama-server (node running a tiny script): records each launch, then either answers
 * /health after a delay, exits with an out-of-memory line, or never becomes ready.
 */
const fake = `
const http = require('node:http'), fs = require('node:fs')
const a = process.argv.slice(2), port = Number(a[a.indexOf('--port') + 1]), [dir, mode, delay] = a
fs.appendFileSync(dir + '/launches', process.pid + '\\n')
if (mode === 'fail') setTimeout(() => { console.error('0.01 E ggml: failed to allocate buffer (out of memory)'); setTimeout(() => process.exit(1), 50) }, Number(delay))
else if (mode === 'ok') setTimeout(() => http.createServer((q, r) => r.end('ok')).listen(port, '127.0.0.1'), Number(delay))
else setInterval(() => {}, 1000)
`
const dirs: string[] = [], servers: LlamaProcess[] = []
afterEach(() => { for (const s of servers.splice(0)) s.stop(); for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
function setup(timeoutMs = 20000) {
  const dir = mkdtempSync(join(tmpdir(), 'llama-')); dirs.push(dir)
  writeFileSync(join(dir, 'fake.cjs'), fake)
  const server = new LlamaProcess({ server: process.execPath, log: join(dir, 'llm.log'), preferredPort: 23000 + Math.floor(Math.random() * 2000), label: '本地模型', timeoutMs }); servers.push(server)
  const launches = () => existsSync(join(dir, 'launches')) ? readFileSync(join(dir, 'launches'), 'utf8').trim().split('\n').map(Number) : []
  return { dir, server, launches, args: (mode: string, delay = 600) => [join(dir, 'fake.cjs'), dir, mode, String(delay)] }
}
const alive = (pid: number) => { try { process.kill(pid, 0); return true } catch { return false } }
const gone = async (pid: number) => { for (let i = 0; i < 40 && alive(pid); i++) await new Promise(r => setTimeout(r, 100)); return !alive(pid) }

describe('local model server start (R043)', () => {
  test('callers at the same time share one server', async () => {
    const { server, launches, args } = setup()
    const ports = await Promise.all([1, 2, 3, 4].map(() => server.start(args('ok'))))
    expect(new Set(ports).size).toBe(1)
    expect(launches()).toHaveLength(1)
    expect(server.running).toBe(true)
    expect(await server.start(args('ok'))).toBe(ports[0])   // already up: no new launch
    expect(launches()).toHaveLength(1)
    const [pid] = launches(); server.stop()
    expect(await gone(pid)).toBe(true)
  })
  test('a failed start says why, ends its process, and the next call tries again', async () => {
    const { server, launches, args } = setup()
    const results = await Promise.allSettled([1, 2, 3].map(() => server.start(args('fail', 300))))
    expect(results.every(r => r.status === 'rejected')).toBe(true)
    expect(String((results[0] as PromiseRejectedResult).reason)).toMatch(/本地模型启动失败：显卡或内存不够用/)
    expect(launches()).toHaveLength(1)
    expect(await gone(launches()[0])).toBe(true)
    expect(server.running).toBe(false)
    await expect(server.start(args('ok', 100))).resolves.toBeGreaterThan(0)
    expect(launches()).toHaveLength(2)
  })
  test('a start that never becomes ready times out and leaves nothing behind', async () => {
    const { server, launches, args } = setup(1500)
    await expect(Promise.all([server.start(args('hang')), server.start(args('hang'))])).rejects.toThrow(/本地模型启动超时/)
    expect(launches()).toHaveLength(1)
    expect(await gone(launches()[0])).toBe(true)
  })
  test('stop while starting: the waiting callers are told, the process ends', async () => {
    const { server, launches, args } = setup()
    const pending = server.start(args('ok', 2000))
    for (let i = 0; i < 40 && !launches().length; i++) await new Promise(r => setTimeout(r, 50))
    server.stop()
    await expect(pending).rejects.toThrow(/本地模型已停止/)
    expect(await gone(launches()[0])).toBe(true)
  })
})
