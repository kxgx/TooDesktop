import { spawn, type ChildProcess } from 'node:child_process'
import { createInterface } from 'node:readline'
import { randomBytes, randomUUID } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { existsSync } from 'node:fs'
import { createServer, type Server, type Socket } from 'node:net'
import type { Readable, Writable } from 'node:stream'
import { AppError } from '../core/store.ts'

type Transport = 'stdio' | 'pipe'
export class NativeClient extends EventEmitter {
  private child?: ChildProcess
  private input?: Writable
  private server?: Server
  private sockets = new Set<Socket>()
  private journal?: string
  private closing = false
  private ended = false
  private requests = new Map<string, { resolve: (value: unknown) => void; reject: (error: Error) => void; timer: NodeJS.Timeout }>()
  constructor(private executable: string, private transport: Transport = 'stdio') { super() }
  async open(): Promise<void> {
    if (!existsSync(this.executable)) throw new AppError('backend_unavailable', '找不到桌面交互运行器')
    const ready = new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => done(new AppError('backend_unavailable', '原生运行器启动超时')), 5000)
      const onReady = () => done(), fault = (error: Error) => done(error), closed = () => done(new Error('原生运行器提前退出'))
      const done = (error?: Error) => { clearTimeout(timer); this.off('ready', onReady); this.off('fault', fault); this.off('closed', closed); error ? reject(error) : resolve() }
      this.once('ready', onReady); this.once('fault', fault); this.once('closed', closed)
    })
    if (this.transport === 'stdio') {
      const child = this.child = spawn(this.executable, [], { windowsHide: true, stdio: 'pipe' })
      this.input = child.stdin!
      this.read(child.stdout!)
      let diagnostic = ''
      child.stderr!.on('data', chunk => { diagnostic = (diagnostic + chunk).slice(-2000) })
      child.stdin!.on('error', () => {})
      child.on('error', error => this.emit('fault', error))
      child.on('exit', code => this.disconnected(`原生运行器已退出 (${code}) ${diagnostic}`))
    } else {
      const nonce = randomBytes(32).toString('hex'), pipe = `\\\\.\\pipe\\too-desktop-${process.pid}-${randomUUID()}`
      const server = this.server = createServer(socket => {
        this.sockets.add(socket)
        const timer = setTimeout(() => socket.destroy(), 3000)
        let authenticated = false
        socket.on('error', () => {})
        socket.on('close', () => { clearTimeout(timer); this.sockets.delete(socket); if (authenticated) this.disconnected('原生桌面交互连接已关闭') })
        this.read(socket, message => {
          if (authenticated) return true
          if (this.closing || this.input || message.event !== 'ready' || message.nonce !== nonce) { socket.destroy(); return false }
          authenticated = true; clearTimeout(timer); delete message.nonce
          this.input = socket; server.close()
          return true
        }, () => socket.destroy())
      })
      server.on('error', error => this.emit('fault', error))
      server.listen(pipe, () => {
        if (this.closing) { server.close(); return }
        const args = ['--pipe', pipe, nonce, String(process.pid)]
        this.child = spawn(this.executable, args, { windowsHide: true, stdio: 'ignore' })
        this.child.on('error', error => this.emit('fault', error))
        this.child.on('exit', code => {
          if (!this.input && !this.closing) this.emit('fault', new AppError('backend_unavailable', `Native pipe process exited (${code})`))
        })
      })
    }
    try { await ready } catch (error) { this.emit('fault', error); this.close(); throw error }
  }
  private read(stream: Readable, accept: (message: any) => boolean = () => true, invalid: () => void = () => { this.emit('fault', new Error('原生运行器返回了无效消息')) }) {
    createInterface({ input: stream }).on('line', line => {
      try {
        if (line.length > 8 * 1024 * 1024) throw new Error('oversized native message')
        const msg = JSON.parse(line)
        if (msg.v !== 1 || !accept(msg)) return
        if (msg.event) { if (msg.event === 'journal' && typeof msg.path === 'string') this.journal = msg.path; this.emit(msg.event, msg) }
        else if (this.requests.has(msg.id)) {
          const request = this.requests.get(msg.id)!
          this.requests.delete(msg.id); clearTimeout(request.timer)
          if (msg.ok) request.resolve(msg.data)
          else {
            const error = String(msg.error)
            const message = error === 'desktop_input_unavailable' ? '桌面操作拦截未能启动，演出没有开始。' : error.startsWith('guardian_unavailable') ? '桌面恢复守护进程未能启动，演出没有开始。' : error === 'wallpaper_layer_unavailable' ? '未找到可用的 Windows 桌面壁纸层，演出没有开始。' : error.startsWith('surface_') ? `演出画面无法挂载到桌面，演出没有开始（${error}）。` : error === 'desktop_unavailable' ? '当前不在可交互的 Windows 桌面，演出没有开始。' : error === 'desktop_icons_unavailable' ? '未找到桌面图标，请等待 Windows 资源管理器就绪后重试。' : error
            request.reject(new AppError('execution_failed', message))
          }
        }
      } catch { invalid() }
    })
  }
  private disconnected(message: string) {
    if (this.ended) return
    this.ended = true
    for (const request of this.requests.values()) { clearTimeout(request.timer); request.reject(new Error(message)) }
    this.requests.clear(); this.emit('closed')
  }
  request(type: string, fields: Record<string, unknown> = {}): Promise<unknown> {
    const id = randomUUID()
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.requests.delete(id); reject(new Error(`原生命令超时：${type}`)) }, ['desktop-layout', 'start'].includes(type) ? 15000 : type === 'drag-interaction' ? 130000 : 4000)
      this.requests.set(id, { resolve, reject, timer }); this.send(type, { ...fields, id })
    })
  }
  send(type: string, fields: Record<string, unknown> = {}) { if (this.input?.writable) this.input.write(JSON.stringify({ v: 1, type, ...fields }) + '\n') }
  close() {
    if (this.closing) return
    this.closing = true; this.input?.end(); this.server?.close()
    // Windows named pipes have no TCP-style half-close. Disconnect the handle
    // so the native reader observes parent loss instead of waiting indefinitely.
    for (const socket of this.sockets) socket.destroy()
    if (!this.input) { this.child?.kill(); this.disconnected('桌面交互准备已取消') }
    const child = this.child
    if (child && this.transport === 'stdio') setTimeout(() => { if (child.exitCode === null && !child.killed) child.kill() }, 2500).unref()
  }
  async waitForRecovery(timeoutMs = 35000) {
    const deadline = Date.now() + timeoutMs
    while (this.journal && existsSync(this.journal)) {
      if (Date.now() > deadline) return false
      await new Promise(resolve => setTimeout(resolve, 100))
    }
    return true
  }
}
