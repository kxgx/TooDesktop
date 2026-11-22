import { spawn, type ChildProcess } from 'node:child_process'
import { randomBytes, randomUUID } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { createServer, type Server, type Socket } from 'node:net'
import { nativeImage, type BrowserWindowConstructorOptions, type Rectangle } from 'electron'
import { desktopHostFlag, errorText, readMessages, writeMessage, type HostMessage } from './desktop-host-wire.ts'

// docs/contracts/desktop-host-v1.md: every surface that Windows parents into Explorer's desktop lives in a separate
// TooDesktop process. The main process keeps only these proxies, so a hung Explorer (or a crash in a desktop child
// window) can stall or end that process, never the application, its data or its chat.

export type ResolvedMedia = { path: string; type: string; cache: string }
type Pending = { resolve(value: unknown): void; reject(error: Error): void }
type Options = {
  executable: string
  args: string[]
  env: NodeJS.ProcessEnv
  log(level: 'info' | 'warn' | 'error', message: string, details?: Record<string, unknown>): void
  invoke(id: number, channel: string, args: unknown[]): Promise<unknown>
  emit(id: number, channel: string, args: unknown[]): void
  resolve(url: string): Promise<ResolvedMedia | undefined>
  console(id: number, level: string, message: string, line: number, source: string): void
}

const pingMs = 2000, unresponsiveMs = 8000, connectMs = 20000, crashWindowMs = 60000, crashLimit = 3, backoffMs = 30000

export class RemoteContents extends EventEmitter {
  constructor(readonly id: number, private window: RemoteWindow) { super() }
  send(channel: string, ...args: unknown[]) { this.window.command({ t: 'send', channel, args }) }
  focus() { this.window.command({ t: 'call', method: 'focusContents' }) }
  /** Checks only (synthetic input to the page, never OS input). */
  sendInputEvent(event: unknown) { this.window.command({ t: 'call', method: 'sendInputEvent', args: [event] }) }
  executeJavaScript(code: string) { return this.window.call('executeJavaScript', [code]) }
  insertCSS(css: string) { return this.window.call('insertCSS', [css]) }
  async capturePage() { return nativeImage.createFromBuffer(Buffer.from(await this.window.call('capturePage', []) as string, 'base64')) }
}

/** The subset of BrowserWindow that the desktop-layer controllers use. State reads come from a local mirror. */
export class RemoteWindow extends EventEmitter {
  readonly webContents: RemoteContents
  private hwnd?: number
  private destroyed = false
  private visible = false
  private bounds: Rectangle
  private created: Promise<void>
  private markCreated!: (error?: Error) => void
  constructor(private host: DesktopHost, readonly id: number, options: BrowserWindowConstructorOptions) {
    super()
    this.webContents = new RemoteContents(id, this)
    this.bounds = { x: options.x ?? 0, y: options.y ?? 0, width: options.width ?? 800, height: options.height ?? 600 }
    this.created = new Promise<void>((resolve, reject) => { this.markCreated = error => error ? reject(error) : resolve() })
    this.created.catch(() => {})
  }
  get ownerPid() { return this.host.pid ?? 0 }
  /** @internal */ attached(hwnd: number) { this.hwnd = hwnd; this.markCreated() }
  /** @internal */ gone(reason: string, crashed = true) {
    if (this.destroyed) return
    this.destroyed = true; this.visible = false
    this.markCreated(new Error(reason))
    // Like a local window: an explicit destroy only closes; a lost host also ends the page.
    if (crashed) this.webContents.emit('render-process-gone', {}, { reason: 'killed', exitCode: -1, host: reason })
    this.emit('closed')
  }
  /** @internal */ command(message: HostMessage) { if (!this.destroyed) this.host.post({ ...message, id: this.id }) }
  /** @internal */ async call(method: string, args: unknown[]) {
    await this.created
    if (this.destroyed) throw new Error('桌面宿主窗口已关闭')
    return this.host.request({ t: 'call', id: this.id, method, args })
  }
  /** Resolves once the host has carried out every earlier command (e.g. show before a native position repair). */
  async flush() { await this.call('flush', []) }
  async load(query: Record<string, string> = {}) { await this.created; if (this.destroyed) throw new Error('桌面宿主窗口已关闭'); await this.host.request({ t: 'load', id: this.id, query }) }
  getNativeWindowHandle() {
    if (!this.hwnd || this.destroyed) throw new Error('桌面宿主窗口尚未就绪')
    const buffer = Buffer.alloc(8); buffer.writeBigUInt64LE(BigInt(this.hwnd)); return buffer
  }
  isDestroyed() { return this.destroyed }
  isVisible() { return this.visible }
  getBounds() { return { ...this.bounds } }
  setBounds(bounds: Rectangle) { this.bounds = { ...bounds }; this.command({ t: 'call', method: 'setBounds', args: [bounds] }) }
  setShape(rects: Rectangle[]) { this.command({ t: 'call', method: 'setShape', args: [rects] }) }
  setIgnoreMouseEvents(ignore: boolean) { this.command({ t: 'call', method: 'setIgnoreMouseEvents', args: [ignore] }) }
  show() { this.visible = true; this.command({ t: 'call', method: 'show' }) }
  showInactive() { this.visible = true; this.command({ t: 'call', method: 'showInactive' }) }
  hide() { this.visible = false; this.command({ t: 'call', method: 'hide' }) }
  focus() { this.command({ t: 'call', method: 'focus' }) }
  destroy() { if (this.destroyed) return; this.command({ t: 'call', method: 'destroy' }); this.gone('桌面宿主窗口已关闭', false) }
}

export class DesktopHost {
  private child?: ChildProcess
  private server?: Server
  private socket?: Socket
  private queue: HostMessage[] = []
  private windows = new Map<number, RemoteWindow>()
  private pending = new Map<string, Pending>()
  private nextId = 1_000_000
  private hostPid?: number
  private lastPong = 0
  private timer?: NodeJS.Timeout
  private exits: number[] = []
  private blockedUntil = 0
  private disposed = false
  constructor(private o: Options) {}
  get pid() { return this.hostPid }
  get running() { return !!this.socket }
  /** Starts the host ahead of the first surface, so the startup loading cover does not wait for a cold process. */
  start() { if (!this.disposed && Date.now() >= this.blockedUntil) this.ensure() }

  create(options: BrowserWindowConstructorOptions, payload: unknown) {
    const win = new RemoteWindow(this, this.nextId++, options)
    this.windows.set(win.id, win)
    win.once('closed', () => this.windows.delete(win.id))
    if (this.disposed) { queueMicrotask(() => win.gone('TooDesktop 正在退出')); return win }
    if (Date.now() < this.blockedUntil) { queueMicrotask(() => win.gone('桌面宿主进程多次异常退出，稍后自动重试')); return win }
    this.ensure()
    this.post({ t: 'create', id: win.id, options: JSON.parse(JSON.stringify(options)) as unknown, payload })
    return win
  }
  /** Sends a renderer event to every live desktop host window. */
  broadcast(channel: string, ...args: unknown[]) { for (const window of this.windows.values()) if (!window.isDestroyed()) window.webContents.send(channel, ...args) }
  /** @internal */ post(message: HostMessage) {
    if (this.socket) writeMessage(this.socket, message)
    else if (this.child || this.server) this.queue.push(message)
  }
  /** @internal */ request(message: HostMessage) {
    const rid = randomUUID()
    return new Promise<unknown>((resolve, reject) => { this.pending.set(rid, { resolve, reject }); this.post({ ...message, rid }) })
  }
  private ensure() {
    if (this.child || this.disposed) return
    const pipe = `\\\\.\\pipe\\too-desktop-host-${randomUUID()}`, nonce = randomBytes(32).toString('hex')
    const server = this.server = createServer(socket => {
      if (this.socket || server !== this.server) { socket.destroy(); return }
      let accepted = false
      const timeout = setTimeout(() => { if (!accepted) socket.destroy() }, 5000)
      readMessages(socket, message => {
        if (!accepted) {
          if (message.t !== 'hello' || message.nonce !== nonce || !Number.isInteger(message.pid) || message.pid !== child.pid) { socket.destroy(); return }
          accepted = true; clearTimeout(timeout)
          this.socket = socket; this.hostPid = message.pid as number; this.lastPong = Date.now()
          server.close(); if (this.server === server) this.server = undefined
          for (const queued of this.queue.splice(0)) writeMessage(socket, queued)
          this.timer = setInterval(() => this.heartbeat(), pingMs)
          this.o.log('info', '桌面宿主进程已连接', { pid: this.hostPid })
          return
        }
        this.receive(message)
      }, error => this.o.log('warn', error.message))
      socket.on('error', () => {})
      socket.on('close', () => { if (this.socket === socket) this.lost('桌面宿主连接已断开') })
    })
    server.on('error', error => this.lost(`桌面宿主管道无法创建：${error.message}`))
    server.listen(pipe)
    const child = this.child = spawn(this.o.executable, [...this.o.args, desktopHostFlag, pipe, nonce], { env: this.o.env, stdio: 'ignore', windowsHide: true })
    child.on('error', error => this.lost(`桌面宿主进程无法启动：${error.message}`))
    child.on('exit', (code, signal) => { if (this.child === child) this.lost('桌面宿主进程已退出', { code, signal }) })
    const connect = setTimeout(() => { if (this.child === child && !this.socket) { this.lost('桌面宿主进程启动超时'); this.kill(child) } }, connectMs)
    connect.unref()
    this.o.log('info', '桌面宿主进程启动中', { pid: child.pid })
  }
  private heartbeat() {
    if (!this.socket) return
    if (Date.now() - this.lastPong > unresponsiveMs) {
      // Its UI thread is stuck, typically behind a hung Explorer desktop. End it so Explorer and the
      // desktop recover; the windows report closed and their owners recreate or fail them as usual.
      this.lost('桌面宿主进程长时间无响应，已结束', { silentMs: Date.now() - this.lastPong })
      return
    }
    writeMessage(this.socket, { t: 'ping' })
  }
  private receive(message: HostMessage) {
    const window = typeof message.id === 'number' ? this.windows.get(message.id) : undefined
    switch (message.t) {
      case 'pong': this.lastPong = Date.now(); return
      case 'created': if (window && Number.isSafeInteger(message.hwnd) && (message.hwnd as number) > 0) window.attached(message.hwnd as number); else window?.gone(String(message.error || '桌面宿主窗口创建失败')); return
      case 'result': {
        const pending = this.pending.get(String(message.rid)); if (!pending) return
        this.pending.delete(String(message.rid))
        if (message.ok) pending.resolve(message.value); else pending.reject(new Error(String(message.error || '桌面宿主操作失败')))
        return
      }
      case 'window': {
        if (!window) return
        if (message.event === 'closed') window.gone('桌面宿主窗口已关闭', false)
        else if (message.event === 'blur') window.emit('blur')
        else if (message.event === 'gone') { this.o.log('error', '桌面宿主渲染进程退出', { window: message.id, ...(message.details as object) }); window.webContents.emit('render-process-gone', {}, message.details) }
        else if (message.event === 'unresponsive') this.o.log('warn', '桌面宿主窗口长时间无响应', { window: message.id })
        else if (message.event === 'fail-load') this.o.log('error', '桌面宿主页面加载失败', { window: message.id, ...(message.details as object) })
        return
      }
      case 'console': if (window) this.o.console(window.id, String(message.level), String(message.message), Number(message.line) || 0, String(message.source || '')); return
      case 'log': this.o.log(message.level === 'error' ? 'error' : message.level === 'warn' ? 'warn' : 'info', String(message.message), message.details as Record<string, unknown> | undefined); return
      case 'invoke': {
        const rid = message.rid, args = Array.isArray(message.args) ? message.args : []
        if (!window) { this.post({ t: 'reply', rid, ok: true, value: { ok: false, error: '请求来源无效' } }); return }
        void this.o.invoke(window.id, String(message.channel), args).then(value => this.post({ t: 'reply', rid, ok: true, value }), error => this.post({ t: 'reply', rid, ok: false, error: errorText(error) }))
        return
      }
      case 'emit': if (window) this.o.emit(window.id, String(message.channel), Array.isArray(message.args) ? message.args : []); return
      case 'resolve': {
        const rid = message.rid
        void this.o.resolve(String(message.url)).then(value => this.post({ t: 'reply', rid, ok: true, value: value ?? null }), () => this.post({ t: 'reply', rid, ok: true, value: null }))
        return
      }
    }
  }
  /** Ends the current host (unless told it is quitting by itself) and closes every surface it owned. */
  private lost(reason: string, details: Record<string, unknown> = {}, kill = true) {
    const hadHost = !!(this.child || this.server), child = this.child
    if (kill && child && child.exitCode === null) this.kill(child)
    clearInterval(this.timer); this.timer = undefined
    const socket = this.socket; this.socket = undefined; socket?.destroy()
    this.server?.close(); this.server = undefined
    this.child = undefined; this.hostPid = undefined; this.queue = []
    for (const pending of this.pending.values()) pending.reject(new Error(reason))
    this.pending.clear()
    for (const window of [...this.windows.values()]) window.gone(reason)
    if (!hadHost || this.disposed) return
    this.o.log('error', reason, details)
    const now = Date.now(); this.exits = [...this.exits.filter(at => now - at < crashWindowMs), now]
    if (this.exits.length >= crashLimit) { this.blockedUntil = now + backoffMs; this.exits = []; this.o.log('error', '桌面宿主进程多次异常退出，暂停重启', { pauseMs: backoffMs }) }
  }
  private kill(child: ChildProcess) {
    // The Chromium children (renderer, GPU) go with the tree.
    const fallback = () => { if (child.exitCode === null) child.kill() }
    if (!child.pid) { fallback(); return }
    const taskkill = spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true })
    taskkill.on('error', fallback); taskkill.on('exit', fallback)
  }
  dispose() {
    if (this.disposed) return
    this.disposed = true
    const child = this.child
    if (this.socket) writeMessage(this.socket, { t: 'quit' })
    this.lost('TooDesktop 正在退出', {}, false)
    if (child) setTimeout(() => { if (child.exitCode === null) this.kill(child) }, 1500).unref()
  }
}
