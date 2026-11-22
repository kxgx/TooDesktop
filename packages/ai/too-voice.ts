import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, appendFileSync } from 'node:fs'
import { join } from 'node:path'
import { createInterface } from 'node:readline'

export type VoiceEvent =
  | { event: 'state'; state: 'off' | 'sleeping' | 'awake' | 'hearing' | 'thinking' }
  | { event: 'wake'; keyword: string }
  | { event: 'utterance'; text: string }
  /** Online recognition: a finished sentence saved as WAV; answer with request('transcribed', { rid, text | error }). */
  | { event: 'transcribe'; rid: string; path: string }
  | { event: 'error'; message: string }

/**
 * too-voice.exe (native/voice-engine): wake word, speech detection, recognition and synthesis, all local.
 * One JSON object per line; requests carry an id and get {id, ok, ...} back, listening sends {event}.
 */
export class TooVoiceEngine {
  private child?: ChildProcessWithoutNullStreams
  private ready?: Promise<{ models: Record<string, string | null> }>
  private pending = new Map<string, { resolve(value: any): void; reject(error: Error): void }>()
  /** dotnetRoot: the .NET runtime shipped with the app (the engine is framework-dependent). */
  /** Small models shipped with the app (vad, wake, and the memory's embedding model). */
  get bundledModels() { return this.o.bundled }
  constructor(private o: { exe: string; root: string; models: string; /** Small models shipped with the app (vad, wake). */ bundled?: string; dotnetRoot?: string; onEvent(event: VoiceEvent): void; log(text: string): void }) {
    mkdirSync(o.root, { recursive: true })
  }
  get available() { return existsSync(this.o.exe) }
  speechPath(id: string) { if (!/^[a-f0-9-]{36}$/.test(id)) throw Error('无效语音'); return join(this.o.root, 'speech', id + '.wav') }

  start() {
    if (this.ready) return this.ready
    if (!this.available) return Promise.reject(Error('缺少本地语音组件'))
    const child = this.child = spawn(this.o.exe, ['--root', this.o.root, '--models', this.o.models, ...(this.o.bundled ? ['--bundled', this.o.bundled] : [])], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'], env: this.o.dotnetRoot ? { ...process.env, DOTNET_ROOT: this.o.dotnetRoot, DOTNET_MULTILEVEL_LOOKUP: '0' } : process.env })
    this.ready = new Promise((resolve, reject) => {
      const lines = createInterface({ input: child.stdout })
      lines.on('line', line => {
        let message: any
        try { message = JSON.parse(line) } catch { return }
        if (message.ready) { resolve({ models: message.models }); return }
        if (message.event) { this.o.onEvent(message as VoiceEvent); return }
        const job = this.pending.get(message.id)
        if (job) { this.pending.delete(message.id); message.ok ? job.resolve(message) : job.reject(Error(message.error || '本地语音处理失败')) }
      })
      child.stderr.on('data', b => appendFileSync(join(this.o.root, 'engine.log'), b))
      const failed = (error: Error) => {
        if (this.child !== child) return
        this.child = undefined; this.ready = undefined
        for (const job of this.pending.values()) job.reject(error)
        this.pending.clear(); reject(error); lines.close()
        this.o.onEvent({ event: 'state', state: 'off' })
      }
      child.once('error', failed)
      child.once('exit', code => failed(Error('本地语音组件已停止（' + code + '）')))
    })
    return this.ready
  }

  async request<T = any>(op: string, data: Record<string, unknown> = {}): Promise<T> {
    await this.start()
    const id = randomUUID()
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.child!.stdin.write(JSON.stringify({ id, op, ...data }) + '\n')
    })
  }

  stop() { const child = this.child; this.child = undefined; this.ready = undefined; child?.stdin.end(); setTimeout(() => child?.kill(), 3000) }
}
