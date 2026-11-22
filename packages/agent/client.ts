import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import { dirname, delimiter } from 'node:path'
import { childEnvironment } from '../integrations/local-model.ts'
import { hostMessageSchema, type HostMessage } from '../contracts/assistant.ts'
import runtimeConfig from '../../config/agent-runtime.json' with { type: 'json' }

export type HostPaths = { node: string; host: string }
/** The host was closed on purpose (a newer one replaces it): not a failure, nothing to diagnose. */
export class AgentClosedError extends Error { constructor() { super('助手已关闭'); this.name = 'AgentClosedError' } }
export class AgentClient {
  private child?: ChildProcess
  private starting?: Promise<void>
  /** The process close() is ending: its exit is expected. */
  private closing?: ChildProcess
  private requests = new Map<string, { resolve(data: unknown): void; reject(error: Error): void }>()
  onMessage: (message: HostMessage) => void = () => {}
  onExit: () => void = () => {}
  constructor(private root: string, readonly paths: HostPaths, private diagnostic: (details: Record<string, unknown>) => void = () => {}) {}
  available() { return existsSync(this.paths.node) && existsSync(this.paths.host) }
  async start() {
    if (this.starting) return this.starting
    this.starting = new Promise<void>((resolve, reject) => {
      if (!this.available()) { reject(new Error('助手运行组件缺失，请使用完整版本或运行 agent:prepare')); return }
      const inherited = childEnvironment(), environment = { ...inherited, PATH: dirname(this.paths.node) + delimiter + (inherited.PATH || inherited.Path || ''), TOO_AGENT_ROOT: this.root, PI_CODING_AGENT_DIR: this.root, HOME: this.root, USERPROFILE: this.root, APPDATA: this.root, LOCALAPPDATA: this.root, npm_config_cache: this.root + '/pi/npm-cache', HTTPS_PROXY: '', HTTP_PROXY: '', ALL_PROXY: '', OTEL_SDK_DISABLED: 'true', NODE_OPTIONS: '' }
      delete (environment as NodeJS.ProcessEnv).Path
      const child = this.child = spawn(this.paths.node, [this.paths.host], { cwd: this.root, windowsHide: true, stdio: ['ignore', 'ignore', 'pipe', 'ipc'], env: environment })
      let ready = false, startup = ''
      const timeout = setTimeout(() => { reject(new Error('助手进程未就绪，请复制诊断')); child.kill() }, 20000)
      // Only pre-handshake loader output can be diagnostic evidence. After ready,
      // stderr may contain session context, so drain it without retaining content.
      child.stderr?.on('data', bytes => { if (!ready) startup = (startup + bytes.toString()).slice(-8000) })
      child.on('error', error => { clearTimeout(timeout); this.diagnostic({ stage: 'spawn', code: (error as NodeJS.ErrnoException).code }); reject(new Error('助手进程启动失败，请复制诊断')) })
      child.on('message', raw => {
        if (JSON.stringify(raw).length > 24 * 1024 * 1024) { child.kill(); return }
        const parsed = hostMessageSchema.safeParse(raw); if (!parsed.success) { child.kill(); return }
        const message = parsed.data
        if (message.type === 'ready') {
          const versions = message.data as { node?: string; pi?: string } | undefined
          if (versions?.node !== runtimeConfig.nodeVersion || versions?.pi !== runtimeConfig.piVersion) { clearTimeout(timeout); reject(new Error('助手运行组件版本不匹配，请使用完整版本')); child.kill(); return }
          ready = true; startup = ''; clearTimeout(timeout); resolve(); return
        }
        if (message.type === 'reply') { const request = this.requests.get(message.id); this.requests.delete(message.id); if (message.error) request?.reject(new Error(message.error)); else request?.resolve(message.data); return }
        this.onMessage(message)
      })
      child.once('exit', (code, signal) => {
        const closed = this.closing === child
        clearTimeout(timeout); reject(closed ? new AgentClosedError() : new Error('助手进程意外退出，请复制诊断'))
        if (code !== 0 && !closed) this.diagnostic({ stage: ready ? 'process-exit' : 'initialize', code, signal, ...(!ready ? { startup } : {}) })
        if (this.child === child) { this.child = undefined; this.starting = undefined }
        for (const request of this.requests.values()) request.reject(closed ? new AgentClosedError() : new Error('助手进程中断，请核对已执行操作后继续'))
        this.requests.clear(); this.onExit()
      })
    })
    try { await this.starting } catch (error) { this.starting = undefined; throw error }
  }
  send(message: Record<string, unknown>) { if (this.child?.connected) this.child.send({ v: 1, ...message }, () => {}) }
  async request(type: 'control' | 'native-tool' | 'run' | 'history' | 'steer' | 'fork', sessionId: string, data?: unknown, taskId?: string) {
    await this.start(); const id = randomUUID()
    return new Promise<unknown>((resolve, reject) => { this.requests.set(id, { resolve, reject }); this.send({ id, type, sessionId, taskId, data }) })
  }
  async close() {
    const child = this.child; if (!child) return
    this.closing = child
    await new Promise<void>(resolve => {
      const timer = setTimeout(() => { child.kill() }, 3000)
      child.once('exit', () => { clearTimeout(timer); resolve() })
      if (child.connected) child.disconnect(); else child.kill()
    })
  }
}
