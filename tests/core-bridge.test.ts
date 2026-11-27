import { afterEach, expect, it } from 'vitest'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { coreDownload, coreExtract, coreHardware, coreImport, setCoreCommand } from '../packages/ai/core-bridge.ts'
import type { DownloadProgress } from '../packages/ai/download.ts'
import type { ImportProgress } from '../packages/ai/model-import.ts'

const fixture = fileURLToPath(new URL('./fixtures/fake-too-core.mjs', import.meta.url))
const roots: string[] = []
afterEach(() => { for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true }) })
const temp = () => { const root = mkdtempSync(join(tmpdir(), 'too-core-bridge-')); roots.push(root); return root }
const fake = (behavior: Record<string, unknown>) => setCoreCommand(process.execPath, [fixture, JSON.stringify(behavior)])
const failed = async (pending: Promise<unknown>) => { try { await pending } catch (error) { return error as Error & { code?: string } } throw Error('expected to fail') }
const item = { urls: ['https://mirror.example/model?private=excluded', 'https://official.example/model'], bytes: 10, sha256: 'a'.repeat(64), name: '测试模型' }

it('runs one subcommand per call and keeps the DownloadProgress callback shape', async () => {
  const root = temp(), out = join(root, 'model.bin'), argvFile = join(root, 'argv.json')
  fake({ argvFile, writeOut: '0123456789', progress: [{ phase: 'downloading', completedBytes: 5, totalBytes: 10, bytesPerSecond: 100 }, { phase: 'moving', completedBytes: 10, totalBytes: 10, bytesPerSecond: 0 }] })
  const progress: DownloadProgress[] = []
  await coreDownload(item, out, p => progress.push(p))
  expect(readFileSync(out, 'utf8')).toBe('0123456789')
  expect(progress[0]).toEqual({ phase: 'connecting', file: '测试模型', source: 'mirror.example', attempt: 1, completedBytes: 0, totalBytes: 10, bytesPerSecond: 0 })
  expect(progress.map(p => p.phase)).toEqual(['connecting', 'downloading', 'moving'])
  expect(progress.at(-1)).toMatchObject({ completedBytes: 10, totalBytes: 10 })
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['download', '--out', out, '--bytes', '10', '--sha256', 'a'.repeat(64), '--url', item.urls[0], '--url', item.urls[1]])
})

it('passes proxy, timeout and retry options to the core, and falls back to the environment for the proxy', async () => {
  const root = temp(), out = join(root, 'model.bin'), argvFile = join(root, 'argv.json'), small = { urls: ['https://a.example/m'], bytes: 1, sha256: '0'.repeat(64) }
  fake({ argvFile, writeOut: 'x' })
  await coreDownload(small, out, () => {}, undefined, { proxy: 'http://127.0.0.1:7890', timeoutSecs: 20, idleTimeoutSecs: 45, attempts: 5 })
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['download', '--out', out, '--bytes', '1', '--sha256', '0'.repeat(64), '--url', 'https://a.example/m', '--proxy', 'http://127.0.0.1:7890', '--timeout-secs', '20', '--idle-timeout-secs', '45', '--attempts', '5'])
  process.env.HTTPS_PROXY = 'http://env-proxy:3128'
  try {
    fake({ argvFile, writeOut: 'x' })
    await coreDownload(small, out, () => {}, undefined, { proxy: 'http://explicit:1' })
    const explicit: string[] = JSON.parse(readFileSync(argvFile, 'utf8'))
    expect(explicit[explicit.indexOf('--proxy') + 1]).toBe('http://explicit:1')
    fake({ argvFile, writeOut: 'x' })
    await coreDownload(small, out, () => {})
    const fromEnv: string[] = JSON.parse(readFileSync(argvFile, 'utf8'))
    expect(fromEnv[fromEnv.indexOf('--proxy') + 1]).toBe('http://env-proxy:3128')
    expect(fromEnv).not.toContain('--attempts'); expect(fromEnv).not.toContain('--timeout-secs')
  } finally { delete process.env.HTTPS_PROXY }
})

it('passes error.message through untouched and ignores lines that are not NDJSON', async () => {
  fake({ noise: true, error: { code: 'HASH_MISMATCH', message: '文件校验不一致' } })
  const error = await failed(coreDownload(item, join(temp(), 'model.bin'), () => {}))
  expect(error.message).toBe('文件校验不一致')
  expect(error.code).toBe('HASH_MISMATCH')
})

it('kills the child on AbortSignal and rejects with the abort reason', async () => {
  const root = temp(), out = join(root, 'model.bin')
  fake({ hang: true, partialBytes: 4, progress: [{ phase: 'downloading', completedBytes: 4, totalBytes: 10, bytesPerSecond: 1 }] })
  const controller = new AbortController()
  let downloaded!: () => void
  const progressed = new Promise<void>(resolve => { downloaded = resolve })
  const pending = coreDownload(item, out, p => { if (p.phase === 'downloading') downloaded() }, controller.signal)
  await progressed
  controller.abort(new Error('paused'))
  await expect(pending).rejects.toThrow('paused')
  expect(readFileSync(out + '.partial', 'utf8')).toHaveLength(4)
})

it('extract passes the archive and the target folder, and forwards the plain failure wording', async () => {
  const root = temp(), argvFile = join(root, 'argv.json')
  fake({ argvFile })
  await coreExtract(join(root, 'a.tar.bz2'), join(root, 'into'))
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['extract', '--archive', join(root, 'a.tar.bz2'), '--into', join(root, 'into')])
  fake({ error: { code: 'BAD_ARCHIVE', message: '压缩包已损坏或格式不支持' } })
  await expect(coreExtract('a.zip', 'into')).rejects.toThrow('压缩包已损坏或格式不支持')
})

it('import maps progress and returns imported/skipped, one --file per path', async () => {
  const root = temp(), argvFile = join(root, 'argv.json')
  fake({ argvFile, progress: [{ name: 'a.gguf', stage: '正在放入：对话模型', progress: 0.5 }], data: { imported: [{ name: 'a.gguf', kind: 'llm' }], skipped: [{ name: 'b.zip', reason: '认不出这个压缩包。请放“设置 → 模型”里列出的文件' }] } })
  const stages: ImportProgress[] = []
  const result = await coreImport(['a.gguf', 'b.zip'], join(root, 'models'), p => stages.push(p))
  expect(result.imported).toEqual([{ name: 'a.gguf', kind: 'llm' }])
  expect(result.skipped[0].reason).toContain('认不出')
  expect(stages).toEqual([{ name: 'a.gguf', stage: '正在放入：对话模型', progress: 0.5 }])
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['import', '--models', join(root, 'models'), '--file', 'a.gguf', '--file', 'b.zip'])
})

it('hardware returns the DXGI pick and passes llama-server only when one is given', async () => {
  const root = temp(), argvFile = join(root, 'argv.json')
  fake({ argvFile, data: { gpu: 'Fake GPU', vramGb: 12, ramGb: 32, dedicated: true, source: 'dxgi', llamaDevices: [{ name: 'Fake GPU', mib: 12288 }] } })
  await expect(coreHardware()).resolves.toEqual({ gpu: 'Fake GPU', vramGb: 12, ramGb: 32, dedicated: true, source: 'dxgi', llamaDevices: [{ name: 'Fake GPU', mib: 12288 }] })
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['hardware'])
  await coreHardware('llama-server.exe')
  expect(JSON.parse(readFileSync(argvFile, 'utf8'))).toEqual(['hardware', '--llama-server', 'llama-server.exe'])
})

it('a core that answers nothing, or never starts, reports plain Chinese without paths', async () => {
  fake({ noResult: true })
  const missing = await failed(coreHardware())
  expect(missing.message).toBe('底层核心没有返回结果，请重新安装应用后再试')
  setCoreCommand(join(temp(), 'missing-too-core.exe'))
  const broken = await failed(coreHardware())
  expect(broken.message).toBe('缺少底层核心组件，请重新安装应用后再试')
  for (const message of [missing.message, broken.message]) expect(message).not.toMatch(/[A-Za-z]:[\\/]|%[A-Z_]+%/)
})
