import { spawn, execFile, type ChildProcess } from 'node:child_process'
import { mkdirSync, createWriteStream } from 'node:fs'
import { join } from 'node:path'
import { createServer } from 'node:net'
import { randomUUID } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'
import config from '../../config/models.json' with { type: 'json' }
import files from '../../config/flash-next-files.json' with { type: 'json' }
import { childEnvironment } from './local-model.ts'
import type { FlashNextPaths } from '../ai/flash-next-installation.ts'

export function flashNextArgs(paths: FlashNextPaths, key: string) {
  const c = config.flashNext
  return ['--model', join(paths.models, files.files.find(f => f.path.endsWith('00001-of-00004.gguf'))!.path),
    '--mmproj', join(paths.models, 'mmproj-F16.gguf'), '--alias', c.model, '--host', '127.0.0.1', '--port', '11436',
    '--api-key', key, '--no-webui', '--offline', '--parallel', '1', '--ctx-size', String(c.contextLength),
    '--threads', String(c.threads), '--threads-batch', String(c.threads), '--batch-size', String(c.prefillBatch), '--ubatch-size', String(c.prefillBatch),
    '--gpu-layers', 'all', '--n-cpu-moe', String(c.cpuMoeLayers), '--override-tensor', 'per_layer_token_embd=CPU',
    '--load-mode', 'mmap', '--flash-attn', 'on', '--cache-type-k', 'q8_0', '--cache-type-v', 'q8_0',
    ...(c.speculativeTokens > 0 ? ['--model-draft', join(paths.models, 'MTP/mtp-Qwen3.8-Flash-Next-shared-Q8_0.gguf'), '--spec-type', 'draft-mtp', '--spec-draft-n-max', String(c.speculativeTokens), '--spec-draft-type-k', 'q8_0', '--spec-draft-type-v', 'q8_0'] : []),
    '--jinja', '--chat-template-kwargs', JSON.stringify({ reasoning_effort: c.reasoningEffort }),
    '--temp', '1.0', '--top-p', '0.95', '--top-k', '20', '--min-p', '0', '--repeat-penalty', '1.0',
    '--log-verbosity', '3']
}
export type LlamaRuntimeOptions = { label: string; endpoint: string; logName: string; args: typeof flashNextArgs }
const defaultRuntime: LlamaRuntimeOptions = { label: 'Flash-Next', endpoint: config.flashNext.endpoint, logName: 'flash-next.log', args: flashNextArgs }
export class FlashNextRuntime {
  private process?: ChildProcess
  readonly key = randomUUID()
  constructor(readonly paths: FlashNextPaths, private evidence: (line: string) => void = () => {}, private options = defaultRuntime) {}
  async start(signal: AbortSignal) {
    signal.throwIfAborted()
    if (this.process && this.process.exitCode === null) return
    await new Promise<void>((resolve, reject) => {
      const server = createServer(); server.once('error', () => reject(Error(`${this.options.label} 本地端口 ${new URL(this.options.endpoint).port} 被其他程序占用`)))
      server.listen(Number(new URL(this.options.endpoint).port), '127.0.0.1', () => server.close(() => resolve()))
    })
    signal.throwIfAborted(); mkdirSync(this.paths.logs, { recursive: true })
    const log = createWriteStream(join(this.paths.logs, this.options.logName), { flags: 'a' })
    const args = this.options.args(this.paths, this.key), modelAlias = args[args.indexOf('--alias') + 1]
    const child = spawn(join(this.paths.runtime, 'llama-server.exe'), args, {
      cwd: this.paths.runtime, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...childEnvironment(), HTTPS_PROXY: '', HTTP_PROXY: '', ALL_PROXY: '', HF_HUB_OFFLINE: '1' }
    })
    this.process = child
    child.stdout?.pipe(log, { end: false }); child.stderr?.pipe(log, { end: false })
    let pendingLine = ''
    const observe = (chunk: Buffer) => {
      pendingLine += chunk.toString('utf8'); const lines = pendingLine.split(/\r?\n/); pendingLine = lines.pop()!.slice(-4096)
      for (const line of lines) if (/offloaded \d+|(?:model|KV|compute) buffer size|CUDA error|failed to load model|error loading model|unknown model architecture|unknown argument|server is listening/.test(line)) this.evidence(line.slice(0, 500))
    }
    child.stdout?.on('data', observe); child.stderr?.on('data', observe)
    let failure: Error | undefined
    child.once('error', error => { failure = error })
    child.once('close', () => { log.end(); if (this.process === child) this.process = undefined })
    try {
      // Large local models can spend minutes reading weights; cancellation remains immediate.
      const deadline = Date.now() + 15 * 60 * 1000
      while (Date.now() < deadline) {
        signal.throwIfAborted()
        if (failure || child.exitCode !== null) throw Error(`${this.options.label} 引擎启动失败（${child.exitCode ?? '启动错误'}），请复制诊断`)
        const ready = await fetch(new URL('models', this.options.endpoint + '/'), { headers: { Authorization: 'Bearer ' + this.key }, redirect: 'error', signal: AbortSignal.any([signal, AbortSignal.timeout(2000)]) })
          .then(async r => { if (!r.ok) { await r.body?.cancel(); return false }; const body = await r.json() as { data?: { id: string }[] }; return body.data?.some(m => m.id === modelAlias) === true }, () => false)
        if (ready) return
        await delay(500, undefined, { signal })
      }
      throw Error(`${this.options.label} 加载未完成，请复制诊断查看引擎日志`)
    } catch (error) { await this.stop(); throw error }
  }
  async stop() {
    const child = this.process
    if (!child || child.exitCode !== null || !child.pid) return
    const exited = new Promise<void>(resolve => child.once('close', () => resolve()))
    if (process.platform === 'win32') {
      await new Promise<void>((resolve, reject) => execFile(join(process.env.SystemRoot || 'C:\\Windows', 'System32/taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true }, error => {
        if (error && child.exitCode === null) reject(Error(`${this.options.label} 引擎未能退出`)); else resolve()
      }))
    } else child.kill()
    await exited
  }
}
