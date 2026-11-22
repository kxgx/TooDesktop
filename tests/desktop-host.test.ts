import { afterEach, expect, it, vi } from 'vitest'
import { fileURLToPath } from 'node:url'
vi.mock('electron', () => ({ nativeImage: { createFromBuffer: (buffer: Buffer) => ({ buffer }) } }))
import { DesktopHost, RemoteWindow } from '../apps/desktop/main/desktop-host-client.ts'

const fixture = fileURLToPath(new URL('./fixtures/desktop-host-fixture.mjs', import.meta.url))
const hosts: DesktopHost[] = []
afterEach(() => { hosts.splice(0).forEach(host => host.dispose()) })

function setup(mode = 'normal') {
  const log = vi.fn(), invoke = vi.fn(async (_id: number, channel: string, args: unknown[]) => ({ ok: true, channel, args })), emit = vi.fn()
  const resolve = vi.fn(async () => ({ path: 'C:\\media\\x.mp4', type: 'video/mp4', cache: 'no-store' }))
  const host = new DesktopHost({ executable: process.execPath, args: [fixture, mode], env: process.env, log, invoke, emit, resolve, console: vi.fn() })
  hosts.push(host)
  return { host, log, invoke, emit, resolve }
}
const replies = (log: ReturnType<typeof vi.fn>) => log.mock.calls.filter(call => call[1] === 'reply').map(call => call[2] as { value: unknown })

it('creates surfaces in the separate process and routes page requests back through the main process', async () => {
  const f = setup(), win = f.host.create({ x: 1, y: 2, width: 56, height: 56 }, { kind: 'interaction-launcher' })
  expect(win).toBeInstanceOf(RemoteWindow)
  expect(win.webContents.id).toBeGreaterThanOrEqual(1_000_000)
  await win.load()
  expect(Number(win.getNativeWindowHandle().readBigUInt64LE())).toBe(4242)
  expect(win.ownerPid).toBeGreaterThan(0)
  expect(win.ownerPid).not.toBe(process.pid)
  await vi.waitFor(() => expect(replies(f.log)).toHaveLength(2))
  expect(f.invoke).toHaveBeenCalledWith(win.webContents.id, 'too:request', [{ type: 'ping' }])
  expect(f.emit).toHaveBeenCalledWith(win.webContents.id, 'too:media', [{ type: 'ready' }])
  expect(f.resolve).toHaveBeenCalledWith('too-asset://media/x')
  expect(replies(f.log).map(r => r.value)).toContainEqual({ ok: true, channel: 'too:request', args: [{ type: 'ping' }] })
  expect(await win.webContents.executeJavaScript('1+1')).toBe('ran:1+1')
  // The main window's theme reaches every host window (they cannot see its localStorage).
  const other = f.host.create({}, { kind: 'desktop-loading' }); await other.load()
  f.host.broadcast('too:event', { type: 'appearance', preference: 'dark' })
  await vi.waitFor(() => expect(f.log.mock.calls.filter(call => call[1] === 'send').map(call => (call[2] as { id: number }).id).sort()).toEqual([win.webContents.id, other.webContents.id]))
  expect(f.log).toHaveBeenCalledWith('info', 'send', { id: other.webContents.id, channel: 'too:event', args: [{ type: 'appearance', preference: 'dark' }] })
  // Mirrored state for synchronous reads.
  win.showInactive(); expect(win.isVisible()).toBe(true); win.hide(); expect(win.isVisible()).toBe(false)
  win.setBounds({ x: 5, y: 6, width: 7, height: 8 }); expect(win.getBounds()).toEqual({ x: 5, y: 6, width: 7, height: 8 })
  const closed = vi.fn(), gone = vi.fn(); win.once('closed', closed); win.webContents.on('render-process-gone', gone)
  win.destroy(); expect(closed).toHaveBeenCalledOnce(); expect(gone).not.toHaveBeenCalled(); expect(win.isDestroyed()).toBe(true)
})

it('closes every surface when the host process exits and starts a fresh one on the next surface', async () => {
  const f = setup(), first = f.host.create({}, { kind: 'overlay' }), second = f.host.create({}, { kind: 'desktop-loading' })
  await Promise.all([first.load(), second.load()])
  const pid = first.ownerPid, closed = vi.fn(), gone = vi.fn()
  first.once('closed', closed); first.webContents.on('render-process-gone', gone)
  void first.call('crash', []).catch(() => {})
  await vi.waitFor(() => expect(closed).toHaveBeenCalledOnce())
  expect(gone).toHaveBeenCalledOnce(); expect(second.isDestroyed()).toBe(true)
  await expect(first.load()).rejects.toThrow()
  expect(f.log.mock.calls.some(call => call[0] === 'error' && /桌面宿主(进程已退出|连接已断开)/.test(call[1]))).toBe(true)
  const third = f.host.create({}, { kind: 'interaction-launcher' }); await third.load()
  expect(third.ownerPid).not.toBe(pid)
})

it('ends a host that stops answering, so a hung desktop cannot hold the application', async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'Date'] })
  try {
    const f = setup(), win = f.host.create({}, { kind: 'interaction-launcher' })
    await vi.waitFor(() => expect(f.host.running).toBe(true), { timeout: 10000, interval: 20 })
    await win.load()
    const closed = vi.fn(); win.once('closed', closed)
    void win.call('hang', []).catch(() => {})
    for (let i = 0; i < 6 && !closed.mock.calls.length; i++) { await vi.advanceTimersByTimeAsync(2000); await new Promise(r => setImmediate(r)) }
    expect(closed).toHaveBeenCalledOnce()
    expect(f.log).toHaveBeenCalledWith('error', '桌面宿主进程长时间无响应，已结束', expect.anything())
  } finally { vi.useRealTimers() }
})

it('rejects a process that does not present the nonce, and pauses restarts after repeated exits', async () => {
  const f = setup('wrong-nonce'), win = f.host.create({}, { kind: 'overlay' })
  await expect(win.load()).rejects.toThrow()
  for (let i = 0; i < 3; i++) await expect(f.host.create({}, { kind: 'overlay' }).load()).rejects.toThrow()
  expect(f.log).toHaveBeenCalledWith('error', '桌面宿主进程多次异常退出，暂停重启', { pauseMs: 30000 })
  const blocked = f.host.create({}, { kind: 'overlay' })
  await expect(blocked.load()).rejects.toThrow('稍后自动重试')
})
