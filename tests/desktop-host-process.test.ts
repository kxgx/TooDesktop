import { afterAll, expect, it, vi } from 'vitest'
import { createServer, type Socket } from 'node:net'
import { randomBytes, randomUUID } from 'node:crypto'

// The real desktop host module (docs/contracts/desktop-host-v1.md) against a fake Electron and a real pipe
// standing in for the main process. Electron's own window / contents ids must never leak into the wire.
const fixture = vi.hoisted(() => ({ handles: new Map<string, (...args: any[]) => unknown>(), listeners: new Map<string, (...args: any[]) => void>(), frame: {}, sent: [] as unknown[][] }))
vi.mock('electron', () => {
  class BrowserWindow {
    id = 7
    webContents = { id: 55, mainFrame: fixture.frame, on() {}, setWindowOpenHandler() {}, send: (...args: unknown[]) => fixture.sent.push(args) }
    on() {} once() {}
    isDestroyed() { return false }
    getNativeWindowHandle() { const b = Buffer.alloc(8); b.writeBigUInt64LE(4242n); return b }
  }
  return {
    app: { on() {}, whenReady: () => Promise.resolve(), exit: vi.fn() },
    BrowserWindow,
    ipcMain: { handle: (channel: string, fn: (...args: any[]) => unknown) => fixture.handles.set(channel, fn), on: (channel: string, fn: (...args: any[]) => void) => fixture.listeners.set(channel, fn) },
    protocol: { handle: vi.fn() },
    session: { defaultSession: { setPermissionRequestHandler: vi.fn() } },
  }
})
import { runDesktopHost } from '../apps/desktop/main/desktop-host.ts'

const pipe = `\\\\.\\pipe\\too-desktop-host-${randomUUID()}`, nonce = randomBytes(32).toString('hex')
const received: Record<string, unknown>[] = []
let socket: Socket | undefined
const server = createServer(s => { socket = s; let buffer = ''; s.setEncoding('utf8'); s.on('data', (chunk: string) => { buffer += chunk; for (let i = buffer.indexOf('\n'); i >= 0; i = buffer.indexOf('\n')) { received.push(JSON.parse(buffer.slice(0, i))); buffer = buffer.slice(i + 1) } }) })
afterAll(() => { socket?.destroy(); server.close() })
const send = (message: object) => socket!.write(JSON.stringify(message) + '\n')
const message = (t: string) => vi.waitFor(() => { const m = received.find(r => r.t === t); if (!m) throw new Error('waiting for ' + t); return m })

it('reports the main process window id for created windows, page requests and media messages', async () => {
  await new Promise<void>(resolve => server.listen(pipe, resolve))
  process.argv.push('--too-desktop-host', pipe, nonce)
  runDesktopHost({ preload: 'preload.cjs', rendererFile: 'index.html', schemes: ['too-asset'] })
  expect(await message('hello')).toMatchObject({ nonce, pid: process.pid })
  send({ t: 'create', id: 1_000_003, options: {}, payload: { kind: 'interaction-launcher' } })
  expect(await message('created')).toMatchObject({ id: 1_000_003, hwnd: 4242 })
  const event = { sender: { id: 55, mainFrame: fixture.frame }, senderFrame: fixture.frame }
  const answer = fixture.handles.get('too:request')!(event, { type: 'snapshot' })
  const invoke = await message('invoke')
  expect(invoke).toMatchObject({ id: 1_000_003, channel: 'too:request', args: [{ type: 'snapshot' }] })
  send({ t: 'reply', rid: invoke.rid, ok: true, value: { ok: true } })
  expect(await answer).toEqual({ ok: true })
  fixture.listeners.get('too:media')!(event, { type: 'ready' })
  expect(await message('emit')).toMatchObject({ id: 1_000_003, channel: 'too:media', args: [{ type: 'ready' }] })
  expect(await fixture.handles.get('too:surface')!(event)).toEqual({ kind: 'interaction-launcher' })
  // A subframe never speaks for the window.
  expect(await fixture.handles.get('too:request')!({ ...event, senderFrame: {} }, {})).toEqual({ ok: false, error: '请求来源无效' })
  send({ t: 'send', id: 1_000_003, channel: 'too:event', args: [{ type: 'interaction' }] })
  await vi.waitFor(() => expect(fixture.sent).toContainEqual(['too:event', { type: 'interaction' }]))
})
