import { existsSync, readdirSync, statSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { LlamaProcess } from './llama-process.ts'
import { checkGguf } from './small-llm.ts'

/**
 * 图零零's own voice: Qwen3-TTS-12Hz-1.7B-Base (Apache-2.0, GGUF + mmproj in models/tts) run by the same bundled
 * llama.cpp server as the chat model, cloning the 3.7 s reference recording on every sentence (/tts with
 * speaker_ref_b64). On a GPU a 4 s sentence takes about 2 s, so sentences are ready before the previous one
 * finishes playing. One slot with a small context keeps it near 3 GB so the chat model keeps the rest of the GPU
 * (the default 4 × 32K slots took ~7 GB and pushed chat layers to the CPU). Started on first use, warmed up once
 * (the first request compiles GPU shaders), kept running.
 *
 * Too slow is as bad as silent: a PC without a usable GPU would make her pause for many seconds per sentence. If
 * sentences keep taking longer than they last, `slow` turns on and TulingChat uses the voice engine's MeloTTS
 * until the app restarts. Without the model files MeloTTS is used as well.
 */
export class VoiceClone {
  private server: LlamaProcess
  private reference?: { path: string; b64: string }
  private slowRuns = 0
  slow = false
  constructor(private o: { server: string; models: string; /** 图零零's recording; voice() overrides it with the active character's own. */ reference: string; voice?(): string | undefined; log: string }) {
    this.server = new LlamaProcess({ server: o.server, log: o.log, preferredPort: 11462, label: '图零零的声音', timeoutMs: 180000, warmup: port => this.request(port, '嗯。') })
  }

  private files() {
    const dir = join(this.o.models, 'tts')
    if (!existsSync(dir)) return {}
    const gguf = readdirSync(dir).filter(f => f.toLowerCase().endsWith('.gguf'))
    const pick = (list: string[]) => list.map(f => join(dir, f)).sort((a, b) => statSync(b).size - statSync(a).size)[0]
    return { model: pick(gguf.filter(f => !/mmproj/i.test(f))), mmproj: pick(gguf.filter(f => /mmproj/i.test(f))) }
  }
  missing(): string | undefined {
    if (!existsSync(this.o.server)) return '缺少本地模型运行组件，请重新安装 TooDesktop'
    if (!existsSync(this.o.reference)) return '缺少图零零的参考声音，请重新安装 TooDesktop'
    const { model, mmproj } = this.files()
    if (!model) return 'models/tts：需要声音模型文件（Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf）'
    if (!mmproj) return 'models/tts：还需要 mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf'
    return checkGguf(model, 512 * 1024 ** 2, 'models/tts') ?? checkGguf(mmproj, 100 * 1024 ** 2, 'models/tts')
  }
  /** Use the cloned voice for the next sentence? */
  get ready() { return !this.slow && !this.missing() }

  /** Start the server (first use), wait until it answers and warm it up. */
  async ensure() {
    const missing = this.missing(); if (missing) throw Error(missing)
    const { model, mmproj } = this.files()
    return this.server.start(['-m', model!, '-mm', mmproj!, '-ngl', '99', '-c', '4096', '-np', '1', '-fa', 'off', '--tts-lang', 'zh'])
  }

  /** reference: a WAV to clone for this sentence (an expression's own recording); default = her voice. */
  private async request(port: number, text: string, reference?: string) {
    const path = reference || this.o.voice?.() || this.o.reference
    if (this.reference?.path !== path) this.reference = { path, b64: readFileSync(path).toString('base64') }
    const r = await fetch(`http://127.0.0.1:${port}/tts`, {
      method: 'POST', headers: { 'content-type': 'application/json' }, signal: AbortSignal.timeout(60000),
      body: JSON.stringify({ input: text, lang: 'zh', speaker_ref_b64: this.reference.b64, response_format: 'wav' }),
    })
    if (!r.ok) throw Error('声音生成失败（' + r.status + '）')
    const wav = Buffer.from(await r.arrayBuffer())
    if (wav.length < 1000 || wav.toString('ascii', 0, 4) !== 'RIFF') throw Error('声音生成失败（空音频）')
    return wav
  }

  /** Speak `text` in 图零零's voice into a WAV file. */
  async synthesize(text: string, file: string, reference?: string) {
    const port = await this.ensure()
    const started = Date.now()
    const wav = await this.request(port, text, reference)
    // 24 kHz 16-bit mono: bytes / 48000 = seconds of audio. Three sentences in a row slower than real time = no GPU.
    const seconds = (wav.length - 44) / 48000, took = (Date.now() - started) / 1000
    this.slowRuns = took > seconds * 1.2 && took > 3 ? this.slowRuns + 1 : 0
    if (this.slowRuns >= 3) { this.slow = true; this.server.stop() }
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, wav)
  }

  stop() { this.server.stop() }
}
