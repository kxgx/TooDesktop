import { existsSync, readdirSync, statSync, openSync, readSync, closeSync, mkdirSync, rmSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { createHash } from 'node:crypto'
import type { AIChatRequest } from '../contracts/assistant.ts'
import type { ModelProfile } from '../contracts/models.ts'
import { requestEndpointChat } from './remote-chat.ts'
import { LlamaProcess } from './llama-process.ts'
import { selectedChatModel } from './model-import.ts'

/**
 * 图零零's own local chat model: a GGUF the user puts in models/llm (recommended Qwen3.6-35B-A3B UD-Q4_K_M,
 * Apache-2.0, MoE with ~3B active parameters, so it answers like a small model), run by the bundled llama.cpp
 * server (Vulkan build: NVIDIA, AMD and Intel GPUs). --fit places layers / MoE experts to fit the GPU memory,
 * small context, thinking off, started on first use and kept warm.
 */
export class SmallChatModel {
  private server: LlamaProcess
  private cacheFile = ''
  private saving = false
  constructor(private o: { server: string; models: string; log: string }) {
    // A 20 GB model loads in well under a minute from SSD; allow slow disks. After loading, the prompt cache of the
    // last session is restored, so her first answer does not have to read the whole persona + tools again.
    this.server = new LlamaProcess({ server: o.server, log: o.log, preferredPort: 11461, label: '本地模型', timeoutMs: 300000, warmup: port => this.slot(port, 'restore').catch(() => {}) })
  }
  private get cacheDir() { return join(dirname(this.o.log), 'kv') }
  /** llama.cpp slot save / restore: the processed prompt (persona, tools, conversation) as a file per model. */
  private async slot(port: number, action: 'save' | 'restore') {
    if (!this.cacheFile || action === 'restore' && !existsSync(join(this.cacheDir, this.cacheFile))) return
    const r = await fetch(`http://127.0.0.1:${port}/slots/0?action=${action}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ filename: this.cacheFile }), signal: AbortSignal.timeout(60000) })
    if (!r.ok && action === 'restore') rmSync(join(this.cacheDir, this.cacheFile), { force: true })   // made by another llama.cpp / settings
  }
  /** Keep the prompt cache for next time (after a finished answer; one save at a time). */
  saveCache() {
    if (!this.server.running || this.saving) return
    this.saving = true
    void this.server.start([]).then(port => this.slot(port, 'save')).catch(() => {}).finally(() => { this.saving = false })
  }
  /** The port the running server listens on (11461 unless another program uses it). */
  get port() { return this.server.port || 11461 }
  get running() { return this.server.running }

  /** The model file in models/llm (the largest .gguf there), or undefined. */
  modelFile() {
    const dir = join(this.o.models, 'llm')
    if (!existsSync(dir)) return undefined
    const names = readdirSync(dir).filter(f => f.toLowerCase().endsWith('.gguf') && !/mmproj/i.test(f))
    const chosen = selectedChatModel(dir, names)
    if (chosen) return join(dir, chosen)
    return names.map(f => join(dir, f)).sort((a, b) => statSync(b).size - statSync(a).size)[0]
  }
  missing(): string | undefined {
    if (!existsSync(this.o.server)) return '缺少本地模型运行组件，请重新安装 TooDesktop'
    const file = this.modelFile()
    if (!file) return 'models/llm：需要一个对话模型文件（.gguf，推荐 Qwen3.6-35B-A3B-UD-Q4_K_M.gguf）'
    return checkGguf(file, 1024 ** 3, 'models/llm')
  }

  private profile(): ModelProfile {
    return { id: 'tuling-local', revision: 1, name: '本地小模型', protocol: 'openai-compatible', location: 'local', baseUrl: `http://127.0.0.1:${this.port}/v1`, model: 'local', vision: false, tools: true, contextWindow: 8192, maxTokens: 2048 } as ModelProfile   // R057: a whole character card (persona, greeting, examples) needs more than 1024
  }

  /** Start the server (first use) and wait until it answers. */
  async ensure() {
    const missing = this.missing(); if (missing) throw Error(missing)
    const file = this.modelFile()!
    this.cacheFile = 'chat-' + createHash('sha1').update(basename(file) + ':' + statSync(file).size).digest('hex').slice(0, 12) + '.bin'
    mkdirSync(this.cacheDir, { recursive: true })
    // One conversation = one slot: four slots would reserve four 16K caches and push model layers off the GPU.
    await this.server.start(['-m', file, '-c', '16384', '-np', '1', '--fit', 'on', '--jinja', '--reasoning-budget', '0', '--chat-template-kwargs', '{"enable_thinking":false}', '--slot-save-path', this.cacheDir])
  }

  async chat(request: AIChatRequest, signal: AbortSignal, delta: (text: string) => void) {
    await this.ensure()
    return requestEndpointChat(request, this.profile(), undefined, signal, delta)
  }

  stop() { this.server.stop() }
  /** Where the bundled llama.cpp server and the model folders are (the memory's embedding model uses the same). */
  get paths() { return { server: this.o.server, models: this.o.models, logDir: dirname(this.o.log) } }
}

/** A GGUF starts with its magic and has a sensible size; anything else is a broken or partial download. */
export function checkGguf(file: string, minBytes: number, folder: string) {
  try {
    const fd = openSync(file, 'r'); const magic = Buffer.alloc(4); readSync(fd, magic, 0, 4, 0); closeSync(fd)
    if (magic.toString('ascii') !== 'GGUF' || statSync(file).size < minBytes) return `${folder}：模型文件不完整，请重新下载`
  } catch { return `${folder}：模型文件读不了` }
  return undefined
}
