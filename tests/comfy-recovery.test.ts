import { afterEach, expect, it, vi } from 'vitest'
import { EventEmitter } from 'node:events'
import { PassThrough } from 'node:stream'
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { ComfyUIGenerationBackend } from '../packages/integrations/comfyui-generation.ts'
import type { GenerationInput } from '../packages/generation/backend.ts'

const processMock = vi.hoisted(() => ({ spawn: vi.fn(), execFile: vi.fn() }))
vi.mock('node:child_process', () => processMock)
const roots: string[] = []
afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true }) })
const input: GenerationInput = { projectId: 'test-project', nodeId: 'test-node', variant: 'fl2va', prompt: 'test', durationSeconds: 4, aspectRatio: '16:9', seed: 1, references: [] }

function fixture() {
  const root = mkdtempSync(join(tmpdir(), 'too-comfy-recovery-')); roots.push(root)
  const engineId = 'comfyui-0.34.0-win-cu130', engine = join(root, 'engines', engineId)
  mkdirSync(engine, { recursive: true }); writeFileSync(join(engine, 'python.exe'), 'fixture'); writeFileSync(join(engine, 'main.py'), 'fixture')
  writeFileSync(join(engine, 'engine.json'), JSON.stringify({ schemaVersion: 1, id: engineId, name: 'fixture', version: '0.34.0', kind: 'comfyui', python: 'python.exe', main: 'main.py' }))
  writeFileSync(join(root, 'active.json'), JSON.stringify({ schemaVersion: 1, engineId, packageId: 'minimax-h3-native', port: 8189 }))
  const backend = new ComfyUIGenerationBackend(root, () => {}, join(process.cwd(), 'resources/generation-packages'))
  const children: any[] = [], submitted: string[] = [], interrupts: unknown[] = []
  let online = false, complete = false, historyCalls = 0, submitFailure = false, historyTimeouts = 0
  processMock.spawn.mockImplementation(() => {
    const child = Object.assign(new EventEmitter(), { pid: 100 + children.length, exitCode: null as number | null, stdout: new PassThrough(), stderr: new PassThrough() })
    children.push(child); online = true; return child
  })
  processMock.execFile.mockReset().mockImplementation((_file, _args, _options, callback) => callback(null))
  vi.stubGlobal('WebSocket', undefined)
  vi.stubGlobal('fetch', vi.fn(async (url, init) => {
    init?.signal?.throwIfAborted()
    const path = new URL(url).pathname
    if (path === '/system_stats') { if (!online) throw Error('offline'); return Response.json({}) }
    if (path === '/prompt') { submitted.push(`prompt-${submitted.length}`); if (submitFailure) throw Error('response lost after acceptance'); return Response.json({ prompt_id: submitted.at(-1) }) }
    if (path === '/interrupt') { interrupts.push(JSON.parse(init.body)); return Response.json({}) }
    if (path === '/queue') return Response.json({ queue_running: [[0, submitted.at(-1)]], queue_pending: [] })
    if (path.startsWith('/history/')) {
      historyCalls++
      if (historyTimeouts-- > 0) throw new DOMException('busy GPU held the interpreter', 'TimeoutError')
      return Response.json(complete ? { [submitted.at(-1)!]: { status: { completed: true }, outputs: { save: { videos: [{ filename: 'result.mp4' }] } } } } : {})
    }
    throw Error(`Unexpected route: ${path}`)
  }))
  function exitChild() { const child = children.at(-1)!; online = false; child.exitCode = 1; child.stdout.end(); child.stderr.end(); child.emit('close', 1) }
  return { root, backend, children, submitted, interrupts, exitChild, get historyCalls() { return historyCalls }, timeOutPolls(count: number) { historyTimeouts = count }, failSubmit() { submitFailure = true }, finishNext() { complete = true; mkdirSync(join(root, 'exchange/output'), { recursive: true }); writeFileSync(join(root, 'exchange/output/result.mp4'), 'generated') } }
}

it('keeps cancellation and the input lease pending until the acknowledged-but-stuck process actually exits, then starts a new engine', async () => {
  const f = fixture(), controller = new AbortController(), progress = vi.fn()
  const result = f.backend.run('cancelled', input, progress, controller.signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  controller.abort(new DOMException('cancel', 'AbortError'))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  expect(f.interrupts).toEqual([{ prompt_id: 'prompt-0' }])
  expect(existsSync(join(f.root, 'exchange/input/too-desktop/cancelled'))).toBe(true)
  await expect(f.backend.run('too-early', input, vi.fn(), new AbortController().signal)).rejects.toThrow('另一项任务')
  let closed = false; const closing = f.backend.close().then(() => { closed = true })
  await Promise.resolve(); expect(closed).toBe(false); expect(processMock.execFile).toHaveBeenCalledTimes(1)
  f.exitChild(); await closing
  expect((await result).name).toBe('AbortError')
  expect(existsSync(join(f.root, 'exchange/input/too-desktop/cancelled'))).toBe(false)
  f.finishNext()
  const next = await f.backend.run('retry', input, vi.fn(), new AbortController().signal)
  expect(f.children).toHaveLength(2); expect(existsSync(next.path)).toBe(true)
  const stopped = f.backend.close(); f.exitChild(); await stopped
})

it('retires its own engine on an ambiguous submission failure even without a returned prompt id', async () => {
  const f = fixture(); f.failSubmit()
  const result = f.backend.run('ambiguous', input, vi.fn(), new AbortController().signal).catch(error => error)
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  expect(f.submitted).toHaveLength(1); expect(f.interrupts).toEqual([])
  f.exitChild(); expect((await result).message).toContain('response lost')
})

it('never terminates an unowned service that occupies the configured port', async () => {
  const f = fixture()
  vi.stubGlobal('fetch', vi.fn(async () => Response.json({})))
  await expect(f.backend.run('foreign', input, vi.fn(), new AbortController().signal)).rejects.toThrow('非托管')
  expect(processMock.execFile).not.toHaveBeenCalled(); expect(f.children).toEqual([])
})

it('retains ownership after termination fails and waits for cleanup before any retry can launch', async () => {
  const f = fixture(), controller = new AbortController()
  const result = f.backend.run('failed-cleanup', input, vi.fn(), controller.signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  processMock.execFile.mockImplementationOnce((_file, _args, _options, callback) => callback(Error('termination denied')))
  controller.abort(new DOMException('cancel', 'AbortError'))
  expect((await result).name).toBe('GenerationCleanupError')
  f.finishNext()
  const retry = f.backend.run('retry-cleanup', input, vi.fn(), new AbortController().signal)
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(2))
  expect(f.children).toHaveLength(1)
  f.exitChild(); await retry
  expect(f.children).toHaveLength(2)
  const stopped = f.backend.close(); f.exitChild(); await stopped
})

it('also waits for the process-tree command when the root process closes first', async () => {
  const f = fixture(), controller = new AbortController()
  const result = f.backend.run('tree-cleanup', input, vi.fn(), controller.signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  let acknowledge!: () => void
  processMock.execFile.mockImplementationOnce((_file, _args, _options, callback) => { acknowledge = () => callback(null) })
  controller.abort(new DOMException('cancel', 'AbortError'))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  f.exitChild()
  let completed = false; void result.then(() => { completed = true })
  await new Promise(resolve => setImmediate(resolve)); expect(completed).toBe(false)
  acknowledge(); expect((await result).name).toBe('AbortError')
})

it('survives a transient status timeout without resubmitting or terminating a working engine', async () => {
  const f = fixture(); f.timeOutPolls(1); f.finishNext()
  const result = await f.backend.run('busy-engine', input, vi.fn(), new AbortController().signal)
  expect(existsSync(result.path)).toBe(true); expect(f.submitted).toHaveLength(1)
  expect(f.historyCalls).toBe(2); expect(processMock.execFile).not.toHaveBeenCalled()
  const stopped = f.backend.close(); f.exitChild(); await stopped
})

it('asks on persistent status timeouts and only stops the still-live process when cancelled', async () => {
  const f = fixture(), progress = vi.fn(), controller = new AbortController(); f.timeOutPolls(30)
  const result = f.backend.run('unresponsive-engine', input, progress, controller.signal).catch(error => error)
  await vi.waitFor(() => expect(progress.mock.calls.some(call => call[0].statusUnavailable === true)).toBe(true), { timeout: 2000 })
  expect(processMock.execFile).not.toHaveBeenCalled()
  controller.abort(new DOMException('cancel', 'AbortError'))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  f.exitChild(); expect((await result).name).toBe('AbortError')
})

it('restarts the owned engine when moving between long-reference and ordinary memory budgets', async () => {
  const f = fixture(), path = join(f.root, 'reference.mp4'); writeFileSync(path, 'video fixture')
  const long: GenerationInput = { ...input, variant: 'ref2va', durationSeconds: 15, references: [{ assetId: 'video', kind: 'video', role: 'reference', path }] }
  const frozen = structuredClone(long); f.finishNext()
  await f.backend.run('long-reference', long, vi.fn(), new AbortController().signal)
  const firstArgs = processMock.spawn.mock.calls.at(-1)![1] as string[]
  expect(firstArgs.slice(firstArgs.indexOf('--reserve-vram'), firstArgs.indexOf('--reserve-vram') + 2)).toEqual(['--reserve-vram', '10'])
  expect(long).toEqual(frozen)
  f.finishNext(); const ordinary = f.backend.run('ordinary', input, vi.fn(), new AbortController().signal)
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  expect(f.children).toHaveLength(1); f.exitChild(); await ordinary
  expect(f.children).toHaveLength(2)
  expect(processMock.spawn.mock.calls.at(-1)![1]).not.toContain('--reserve-vram')
  const stopped = f.backend.close(); f.exitChild(); await stopped
})

it('detects a dead execution thread even when the HTTP service and stale queue still respond', async () => {
  const f = fixture()
  const result = f.backend.run('dead-worker', input, vi.fn(), new AbortController().signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  f.children[0].stderr.write('Exception in thread Thread-1 (prompt_')
  f.children[0].stderr.write('worker):\n')
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1), { timeout: 2000 })
  f.exitChild(); expect((await result).message).toContain('执行线程已退出')
})

it('honors an execution_error push even if a crashed worker never commits its history', async () => {
  const f = fixture(), sockets: FakeSocket[] = []
  class FakeSocket extends EventTarget {
    static OPEN = 1
    readyState = 1
    constructor() { super(); sockets.push(this); queueMicrotask(() => this.dispatchEvent(new Event('open'))) }
    close() { this.readyState = 3 }
  }
  vi.stubGlobal('WebSocket', FakeSocket)
  const result = f.backend.run('pushed-failure', input, vi.fn(), new AbortController().signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  sockets[0].dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ type: 'execution_error', data: { node_type: 'MiniMaxH3ReferenceToVideo', exception_type: 'AcceleratorError' } }) }))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1), { timeout: 2000 })
  f.exitChild(); expect((await result).message).toContain('执行 H3 工作流失败')
})

it('distinguishes sampler initialization from steps and keeps decoding visible across repeated sampler snapshots', async () => {
  const f = fixture(), sockets: FakeSocket[] = [], progress = vi.fn(), controller = new AbortController()
  class FakeSocket extends EventTarget {
    static OPEN = 1
    readyState = 1
    constructor() { super(); sockets.push(this); queueMicrotask(() => this.dispatchEvent(new Event('open'))) }
    close() { this.readyState = 3 }
  }
  vi.stubGlobal('WebSocket', FakeSocket)
  const result = f.backend.run('progress-stages', input, progress, controller.signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  const push = (message: unknown) => sockets[0].dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }))
  push({ type: 'progress_state', data: { nodes: { '10': { value: 0, max: 1 } } } })
  expect(progress).toHaveBeenLastCalledWith({ progress: 0.12, stage: '准备采样' })
  const finished = { type: 'progress_state', data: { nodes: { '10': { value: 20, max: 20 } } } }
  push(finished)
  expect(progress.mock.lastCall![0].stage).toBe('H3 采样 20 / 20')
  push({ type: 'executing', data: { node: '11' } })
  push(finished)
  expect(progress).toHaveBeenLastCalledWith({ progress: 0.86, stage: '解码视频' })
  controller.abort(new DOMException('cancel', 'AbortError'))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  f.exitChild(); await result
})

it('observes advancing computation lines but ignores HTTP chatter and duplicate lines', async () => {
  const f = fixture(), progress = vi.fn(), controller = new AbortController()
  const result = f.backend.run('inner-activity', input, progress, controller.signal).catch(error => error)
  await vi.waitFor(() => expect(f.historyCalls).toBeGreaterThan(0))
  f.children[0].stderr.write('[INFO] HTTP /queue\n')
  f.children[0].stderr.write('[INFO] TooDesktop H3 atten')
  f.children[0].stderr.write('tion 0: tokens=241954\n')
  f.children[0].stderr.write('[INFO] TooDesktop H3 attention 0: tokens=241954\n')
  f.children[0].stderr.write('[INFO] TooDesktop H3 sampler MLP 0: tokens=241954\n')
  const activities = progress.mock.calls.map(call => call[0]).filter(item => item.activity)
  expect(activities).toHaveLength(2)
  expect(activities.every(item => item.progress === 0.1)).toBe(true)
  controller.abort(new DOMException('cancel', 'AbortError'))
  await vi.waitFor(() => expect(processMock.execFile).toHaveBeenCalledTimes(1))
  f.exitChild(); await result
})
