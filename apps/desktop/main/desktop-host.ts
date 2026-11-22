import { app, BrowserWindow, ipcMain, protocol, session, type BrowserWindowConstructorOptions, type IpcMainEvent, type IpcMainInvokeEvent } from 'electron'
import { createReadStream, statSync } from 'node:fs'
import { connect, type Socket } from 'node:net'
import { Readable } from 'node:stream'
import { desktopHostFlag, errorText, readMessages, writeMessage, type HostMessage } from './desktop-host-wire.ts'

// docs/contracts/desktop-host-v1.md. This process owns only the desktop-layer surfaces (orb and its panel, the
// loading cover, performance / music / game overlays). It has no data, settings, models or library of its own:
// every renderer request, every media lookup and every permission decision goes back to the main process.

/** id is the main process's RemoteWindow id, never Electron's own window id. */
type Surface = { id: number; win: BrowserWindow; kind: string; payload: unknown }
type Options = { preload: string; rendererUrl?: string; rendererFile: string; schemes: string[] }

const invokeChannels = ['too:request', 'too:companion', 'too:interaction-ui', 'too:tuling']
const emitChannels = ['too:media']

export function runDesktopHost(options: Options) {
  const index = process.argv.indexOf(desktopHostFlag), pipe = process.argv[index + 1], nonce = process.argv[index + 2]
  if (!pipe?.startsWith('\\\\.\\pipe\\too-desktop-host-') || !/^[a-f0-9]{64}$/.test(nonce || '')) { app.exit(2); return }
  const surfaces = new Map<number, Surface>(), byContents = new Map<number, Surface>()
  const pending = new Map<string, { resolve(value: unknown): void; reject(error: Error): void }>()
  let socket: Socket | undefined, nextRequest = 0
  const send = (message: HostMessage) => { if (socket) writeMessage(socket, message) }
  const log = (level: 'info' | 'warn' | 'error', message: string, details?: Record<string, unknown>) => send({ t: 'log', level, message, ...(details ? { details } : {}) })
  const ask = (message: HostMessage) => new Promise<unknown>((resolve, reject) => {
    if (!socket) { reject(new Error('主程序连接已断开')); return }
    const rid = `h${++nextRequest}`; pending.set(rid, { resolve, reject }); send({ ...message, rid })
  })
  const fromSender = (event: IpcMainEvent | IpcMainInvokeEvent) => event.senderFrame === event.sender.mainFrame ? byContents.get(event.sender.id) : undefined

  app.on('window-all-closed', () => {})
  for (const channel of invokeChannels) ipcMain.handle(channel, (event, ...args) => {
    const surface = fromSender(event)
    return surface ? ask({ t: 'invoke', id: surface.id, channel, args }) : { ok: false, error: '请求来源无效' }
  })
  ipcMain.handle('too:surface', event => fromSender(event)?.payload ?? { kind: 'main' })
  for (const channel of emitChannels) ipcMain.on(channel, (event, ...args) => { const surface = fromSender(event); if (surface) send({ t: 'emit', id: surface.id, channel, args }) })

  async function serve(request: Request) {
    try {
      if (!['GET', 'HEAD'].includes(request.method)) return new Response('', { status: 405 })
      const file = await ask({ t: 'resolve', url: request.url }) as { path: string; type: string; cache: string } | null
      if (!file) return new Response('', { status: 404 })
      const size = statSync(file.path).size
      const headers = new Headers({ 'Accept-Ranges': 'bytes', 'Access-Control-Allow-Origin': '*', 'Content-Type': file.type, 'Cache-Control': file.cache })
      const range = request.headers.get('range'), parsed = range && /^bytes=(\d+)-(\d*)$/i.exec(range)
      let start = 0, end = Math.max(0, size - 1), status = 200
      if (range) {
        if (!parsed) return new Response('', { status: 416, headers: { 'Content-Range': `bytes */${size}` } })
        start = Number(parsed[1]); end = parsed[2] ? Math.min(end, Number(parsed[2])) : end
        if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start > end || start >= size) return new Response('', { status: 416, headers: { 'Content-Range': `bytes */${size}` } })
        status = 206; headers.set('Content-Range', `bytes ${start}-${end}/${size}`)
      }
      headers.set('Content-Length', String(size ? end - start + 1 : 0))
      const body = request.method === 'HEAD' || !size ? null : Readable.toWeb(createReadStream(file.path, { start, end })) as unknown as BodyInit
      return new Response(body, { status, headers })
    } catch { return new Response('', { status: 404 }) }
  }

  function create(id: number, windowOptions: BrowserWindowConstructorOptions, payload: unknown) {
    const kind = payload && typeof payload === 'object' && typeof (payload as { kind?: unknown }).kind === 'string' ? (payload as { kind: string }).kind : 'unknown'
    const win = new BrowserWindow({ ...windowOptions, webPreferences: { preload: options.preload, contextIsolation: true, sandbox: true, nodeIntegration: false, backgroundThrottling: false } })
    const contentsId = win.webContents.id, surface = { id, win, kind, payload }
    surfaces.set(id, surface); byContents.set(contentsId, surface)
    win.webContents.on('console-message', details => { if (details.level === 'warning' || details.level === 'error') send({ t: 'console', id, level: details.level, message: details.message, line: details.lineNumber, source: details.sourceId }) })
    win.webContents.on('render-process-gone', (_event, details) => send({ t: 'window', id, event: 'gone', details: { reason: details.reason, exitCode: details.exitCode, surface: kind } }))
    win.webContents.on('did-fail-load', (_event, code, description, url, isMainFrame) => { if (isMainFrame) send({ t: 'window', id, event: 'fail-load', details: { code, description, url, surface: kind } }) })
    win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
    win.webContents.on('will-navigate', event => event.preventDefault())
    win.on('unresponsive', () => send({ t: 'window', id, event: 'unresponsive' }))
    win.on('blur', () => send({ t: 'window', id, event: 'blur' }))
    win.once('closed', () => { surfaces.delete(id); byContents.delete(contentsId); send({ t: 'window', id, event: 'closed' }) })
    send({ t: 'created', id, hwnd: Number(win.getNativeWindowHandle().readBigUInt64LE()) })
  }
  async function load(win: BrowserWindow, query: Record<string, string>) {
    if (options.rendererUrl) { const url = new URL(options.rendererUrl); for (const [key, value] of Object.entries(query)) url.searchParams.set(key, value); await win.loadURL(url.toString()) }
    else await win.loadFile(options.rendererFile, Object.keys(query).length ? { query } : undefined)
  }

  async function call(win: BrowserWindow, method: string, args: unknown[]): Promise<unknown> {
    switch (method) {
      case 'flush': return
      case 'show': win.show(); return
      case 'showInactive': win.showInactive(); return
      case 'hide': win.hide(); return
      case 'focus': win.focus(); return
      case 'focusContents': win.webContents.focus(); return
      case 'destroy': win.destroy(); return
      case 'setBounds': win.setBounds(args[0] as Electron.Rectangle); return
      case 'setShape': win.setShape(args[0] as Electron.Rectangle[]); return
      case 'setIgnoreMouseEvents': win.setIgnoreMouseEvents(args[0] === true); return
      case 'sendInputEvent': win.webContents.sendInputEvent(args[0] as Electron.MouseInputEvent); return
      case 'executeJavaScript': return win.webContents.executeJavaScript(String(args[0]))
      case 'insertCSS': return win.webContents.insertCSS(String(args[0]))
      case 'capturePage': return (await win.webContents.capturePage()).toPNG().toString('base64')
    }
    throw new Error(`桌面宿主不支持的窗口操作：${method}`)
  }

  function receive(message: HostMessage) {
    const surface = typeof message.id === 'number' ? surfaces.get(message.id) : undefined
    const reply = (work: () => Promise<unknown> | unknown) => {
      Promise.resolve().then(work).then(value => send({ t: 'result', rid: message.rid, ok: true, value }), error => send({ t: 'result', rid: message.rid, ok: false, error: errorText(error) }))
    }
    switch (message.t) {
      case 'ping': send({ t: 'pong' }); return
      case 'quit': app.exit(0); return
      case 'reply': {
        const waiting = pending.get(String(message.rid)); if (!waiting) return
        pending.delete(String(message.rid))
        if (message.ok) waiting.resolve(message.value); else waiting.reject(new Error(String(message.error || '主程序未完成请求')))
        return
      }
      case 'create':
        try { create(message.id as number, message.options as BrowserWindowConstructorOptions, message.payload) }
        catch (error) { send({ t: 'created', id: message.id, error: errorText(error) }) }
        return
      case 'load': reply(() => { if (!surface || surface.win.isDestroyed()) throw new Error('窗口已关闭'); return load(surface.win, (message.query || {}) as Record<string, string>) }); return
      case 'send': if (surface && !surface.win.isDestroyed()) surface.win.webContents.send(String(message.channel), ...(Array.isArray(message.args) ? message.args : [])); return
      case 'call': {
        const work = () => { if (!surface || surface.win.isDestroyed()) { if (message.method === 'destroy') return; throw new Error('窗口已关闭') } return call(surface.win, String(message.method), Array.isArray(message.args) ? message.args : []) }
        if (message.rid) reply(work); else { try { const result = work(); if (result instanceof Promise) result.catch(error => log('warn', '桌面宿主窗口操作失败', { method: message.method, error: errorText(error) })) } catch (error) { log('warn', '桌面宿主窗口操作失败', { method: message.method, error: errorText(error) }) } }
        return
      }
    }
  }

  void app.whenReady().then(() => {
    for (const scheme of options.schemes) protocol.handle(scheme, serve)
    // Only the orb may record (voice chat), and only audio — the same rule as the main window's session.
    session.defaultSession.setPermissionRequestHandler((contents, permission, callback, details) => {
      const surface = byContents.get(contents.id)
      callback(surface?.kind === 'interaction-launcher' && permission === 'media' && 'mediaTypes' in details && !!details.mediaTypes?.length && details.mediaTypes.every(type => type === 'audio'))
    })
    const client = connect(pipe)
    client.on('connect', () => { socket = client; send({ t: 'hello', nonce, pid: process.pid }) })
    readMessages(client, receive, error => log('warn', error.message))
    client.on('error', () => {})
    // Without the main process there is nothing to show: never outlive it.
    client.on('close', () => { for (const waiting of pending.values()) waiting.reject(new Error('主程序连接已断开')); app.exit(0) })
  })
}
