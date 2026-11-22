import { existsSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { LlamaProcess } from './llama-process.ts'

/**
 * R040 phase three: a small local embedding model for her memory (D013: about 100 MB, memory never leaves the PC).
 * bge-small-zh-v1.5 (BAAI, MIT) as GGUF, shipped with the app in resources/voice/bundled-models/embed (user decision
 * 11-21: 「B 打进安装包」; a user's own copy in data\models\embed wins), run by the same bundled llama.cpp server on
 * the CPU (it is tiny, so the GPU stays free for the chat model). Without the file nothing changes: recall stays
 * word-based.
 */
export class EmbeddingModel {
  private server: LlamaProcess
  constructor(private o: { server: string; models: string; log: string; /** resources/voice/bundled-models */ bundled?: string }) {
    this.server = new LlamaProcess({ server: o.server, log: o.log, preferredPort: 11471, label: '记忆检索模型', timeoutMs: 60000 })
  }
  /** The model file: the user's own in models/embed, else the one shipped with the app (first .gguf), or undefined. */
  file() {
    for (const dir of [join(this.o.models, 'embed'), ...(this.o.bundled ? [join(this.o.bundled, 'embed')] : [])]) {
      if (!existsSync(dir)) continue
      const name = readdirSync(dir).filter(f => f.toLowerCase().endsWith('.gguf')).sort()[0]
      if (name) return join(dir, name)
    }
    return undefined
  }
  get available() { return Boolean(this.file()) && existsSync(this.o.server) }
  /** Unit vectors for the texts (same order). Starts the server on first use and keeps it for the next call. */
  async embed(texts: string[], signal?: AbortSignal): Promise<number[][]> {
    const file = this.file()
    if (!file) throw Error('还没有放好记忆检索模型')
    if (!texts.length) return []
    // CLS pooling is what bge models are trained with; one 512-token batch fits every memory line.
    const port = await this.server.start(['-m', file, '--embedding', '--pooling', 'cls', '-c', '512', '-b', '512', '-ub', '512', '-ngl', '0', '-t', '4'])
    const out: number[][] = []
    for (let i = 0; i < texts.length; i += 32) {
      const r = await fetch(`http://127.0.0.1:${port}/v1/embeddings`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model: 'memory', input: texts.slice(i, i + 32).map(t => t.slice(0, 400)) }), signal })
      if (!r.ok) throw Error(`记忆检索模型没有回应（HTTP ${r.status}）`)
      const json = await r.json() as { data?: { index: number; embedding: number[] }[] }
      const rows = (json.data ?? []).slice().sort((a, b) => a.index - b.index).map(d => unit(d.embedding))
      if (rows.length !== Math.min(32, texts.length - i)) throw Error('记忆检索模型返回的结果不完整')
      out.push(...rows)
    }
    return out
  }
  stop() { this.server.stop() }
}

/** bge's instruction for a short query searched against passages (the memories are embedded as they are). */
export const EMBED_QUERY = '为这个句子生成表示以用于检索相关文章：'
const unit = (v: number[]) => { const n = Math.hypot(...v) || 1; return v.map(x => x / n) }
/** Cosine of two unit vectors. */
export const cosine = (a: readonly number[], b: readonly number[]) => { let s = 0; for (let i = 0; i < Math.min(a.length, b.length); i++) s += a[i] * b[i]; return s }
