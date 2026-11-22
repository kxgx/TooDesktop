import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import type { InferenceResources } from './resources.ts'
import { tightenPngAlpha } from './png-alpha.ts'

export type LocalImageStatus = { ready: boolean; note?: string; canDownload?: boolean }
export type LocalImageInput = {
  prompt: string
  /** '1:1', '3:4', '9:16', '16:9'… */
  aspectRatio: string
  resolution: '1K' | '2K' | '4K'
  transparent?: boolean
  /** Reference pictures (absolute paths, in order): the same person is drawn from them. */
  references: string[]
  signal: AbortSignal
  progress?(fraction: number): void
}
type Files = { dit?: string; llm?: string; vision?: string; vae?: string }

/** Local image generation needs at least this much GPU memory (Q4 denoiser, weights kept in RAM between stages). */
export const LOCAL_IMAGE_MIN_VRAM_GB = 8
const NOTE = { unsupported: '这台电脑暂不支持本地生图', vram: `这台电脑显存不够，本地生图至少要 ${LOCAL_IMAGE_MIN_VRAM_GB} GB`, missing: '本地还没下载生图模型', downloading: '本地生图模型正在下载' }

/** Which file in models/image is which part (names of the files 一键下载 gets, and of ComfyUI's Qwen-Image-2.1 set). */
export function imageFiles(dir: string): Files {
  if (!existsSync(dir)) return {}
  const names = readdirSync(dir).filter(n => /\.(gguf|safetensors)$/i.test(n))
  const pick = (test: (n: string) => boolean) => { const n = names.filter(test).sort()[0]; return n ? join(dir, n) : undefined }
  return {
    // The denoiser's name starts with it: ComfyUI's prompt enhancers (qwen3.5_9b_qwen_image_2.1_pe_t2i…) only contain it.
    dit: pick(n => /^qwen[-_]?image[-_]?2\.1/i.test(n) && !/vae|text[-_]?encoder/i.test(n)),
    llm: pick(n => /qwen3[-_]?vl/i.test(n) && !/mmproj/i.test(n)),
    vision: pick(n => /mmproj/i.test(n)),
    vae: pick(n => /vae/i.test(n)),
  }
}

/** Nested holds (several pictures at once); wait() resolves once none is left. TulingChat keeps its local models out while held. */
export class Hold {
  private count = 0
  private done?: Promise<void>
  private resume?: () => void
  get held() { return this.count > 0 }
  take() {
    if (this.count++ === 0) this.done = new Promise(resolve => { this.resume = resolve })
    let released = false
    return () => {
      if (released) return
      released = true
      if (--this.count === 0) { this.resume?.(); this.done = undefined }
    }
  }
  async wait() { while (this.done) await this.done }
}

/** Pixel size for an aspect ratio: the long side is 1024 (1K) or 1536 (2K; 4K is too heavy locally and comes out as 2K), both sides multiples of 32. */
export function imageSize(aspectRatio: string, resolution: LocalImageInput['resolution']) {
  const long = resolution === '1K' ? 1024 : 1536
  const [w, h] = aspectRatio.split(':').map(Number)
  if (!(w > 0 && h > 0)) return { width: long, height: long }
  const short = Math.max(256, Math.round(long * Math.min(w, h) / Math.max(w, h) / 32) * 32)
  return w >= h ? { width: long, height: short } : { width: short, height: long }
}

/**
 * How a transparent picture is asked for. The model draws RGBA itself, with or without reference pictures; the
 * last sentence keeps skin and white clothes solid (R027 measured on an RTX 5090, 11-22: from the front panel of
 * the three-view, three seeds, skin / white shirt / black socks / shoes whole; a green screen keyed out after left
 * green edges). The alpha is tightened after.
 */
export const transparentPrompt = (prompt: string) => `This is an RGBA image with transparency. ${prompt.trim()} The image has alpha channel and the background is transparent. The character (skin, hair, white shirt, white socks and every white detail) is fully opaque; only the empty space around the character is transparent.`

/** The command line for one picture (Qwen-Image-2.1 through stable-diffusion.cpp; Turbo weights use their 8-step schedule). */
export function imageArgs(files: Required<Pick<Files, 'dit' | 'llm' | 'vae'>> & Files, input: Pick<LocalImageInput, 'prompt' | 'aspectRatio' | 'resolution' | 'transparent' | 'references'>, out: string, o: { vramGb: number; seed?: number }) {
  const { width, height } = imageSize(input.aspectRatio, input.resolution)
  const prompt = input.transparent ? transparentPrompt(input.prompt) : input.prompt.trim()
  const turbo = /turbo/i.test(files.dit)
  return [
    '--diffusion-model', files.dit, '--vae', files.vae, '--llm', files.llm,
    ...(input.references.length && files.vision ? ['--llm_vision', files.vision] : []),
    ...input.references.flatMap(r => ['-r', r]),
    '-p', prompt, '-W', String(width), '-H', String(height),
    ...(turbo ? ['--sigmas', 'qwen-image-2.1-turbo', '--steps', '8', '--cfg-scale', '1.0'] : ['--steps', '20', '--cfg-scale', '6.0']),
    '--sampling-method', 'euler',
    // Text encoder, denoiser and decoder take turns on the GPU; the rest waits in RAM (measured on an RTX 5090: 21 s vs 15 s all on the GPU).
    '--offload-to-cpu',
    ...(o.vramGb < 12 ? ['--vae-tiling'] : []),
    '-s', String(o.seed ?? Math.floor(Math.random() * 2 ** 31)), '-v', '-o', out,
  ]
}

/** sd-cli's own progress: text encoding, then sampling steps (`| 3/8 - 4.7it/s`; the model-loading bars count MB/s and are skipped), then decoding. */
export function progressOf(line: string, current: number) {
  if (/get_learned_condition completed/.test(line)) return Math.max(current, 0.25)
  const step = /\|\s*(\d+)\/(\d+)\s*-\s*[\d.]+\s*(?:it\/s|s\/it)/.exec(line)
  if (step) return Math.max(current, 0.25 + 0.65 * Number(step[1]) / Math.max(1, Number(step[2])))
  if (/decode_first_stage completed/.test(line)) return Math.max(current, 0.97)
  return current
}

/** A failure in words a first-time user can act on (no GPU memory left looks like a lost device or a stall on Vulkan). */
export function imageFailure(log: string) {
  if (/out of (device )?memory|ErrorOutOfDeviceMemory|failed to allocate|alloc[a-z]* .*failed|device ?lost|ErrorDeviceLost/i.test(log)) return '显存不够，关掉其他占用显卡的程序后再试'
  if (/not in model metadata|failed to load|invalid gguf|validation failed/i.test(log)) return '本地生图模型文件不完整，请在 设置 → 模型 里重新下载'
  if (/no vulkan devices|no (suitable |gpu )?devices? found|failed to (create|initiali[sz]e) (the )?vulkan|vkCreateInstance/i.test(log)) return '显卡驱动不支持本地生图，请更新显卡驱动'
  return '本地生图没有成功，请重试'
}

/**
 * 本地生图 (R060): Qwen-Image-2.1 (Turbo) run by the bundled stable-diffusion.cpp Vulkan build, one sd-cli process per
 * picture. The character studio calls generate() for its steps (三视图, 全身图, 换装, 头像); it waits in the
 * shared GPU queue and holds the local chat / voice models out of GPU memory meanwhile; a transparent picture gets its alpha tightened
 * (the model's edges come out soft). The model is the user's own download (Qwen research licence, personal non-commercial use).
 */
export class LocalImage {
  constructor(private o: {
    /** sd-cli.exe; absent on builds without it (Windows ARM64). */
    exe: string
    /** models/image */
    dir: string
    tmp: string
    hardware(): Promise<{ vramGb?: number }>
    /** True while 一键下载 is fetching the image models. */
    downloading?(): boolean
    resources?: InferenceResources
    /** Free GPU memory held by other local models (chat, voice) before drawing; the returned function lets them back. */
    free?(): (() => void) | void | Promise<(() => void) | void>
    log?(line: string): void
    /** Tests: run sd-cli (args, output text as it comes) and give back its exit code; default spawns the real one. */
    exec?(args: string[], output: (text: string) => void, signal: AbortSignal): Promise<number>
  }) {}

  async status(): Promise<LocalImageStatus> {
    if (!existsSync(this.o.exe)) return { ready: false, note: NOTE.unsupported, canDownload: false }
    const vram = (await this.o.hardware().catch(() => ({ vramGb: 0 }))).vramGb ?? 0
    if (vram < LOCAL_IMAGE_MIN_VRAM_GB) return { ready: false, note: NOTE.vram, canDownload: false }
    if (this.o.downloading?.()) return { ready: false, note: NOTE.downloading, canDownload: false }
    const f = imageFiles(this.o.dir)
    if (!f.dit || !f.llm || !f.vae) return { ready: false, note: NOTE.missing, canDownload: true }
    return { ready: true }
  }

  async generate(input: LocalImageInput): Promise<string> {
    const status = await this.status()
    if (!status.ready) throw Error(status.note)
    const files = imageFiles(this.o.dir) as Required<Pick<Files, 'dit' | 'llm' | 'vae'>> & Files
    if (input.references.length && !files.vision) throw Error('照参考图画还缺一个模型文件，请在 设置 → 模型 里点「下载」补上')
    for (const r of input.references) if (!existsSync(r)) throw Error('参考图找不到了，请重新选一张')
    const vramGb = (await this.o.hardware()).vramGb ?? 0
    mkdirSync(this.o.tmp, { recursive: true })
    const out = join(this.o.tmp, `local-image-${randomUUID()}.png`)
    const work = async () => {
      const release = await this.o.free?.()
      try {
        await this.run(imageArgs(files, input, out, { vramGb }), input)
        if (!existsSync(out)) throw Error('本地生图没有成功，请重试')
        if (input.transparent) await tightenPngAlpha(out).catch(error => this.o.log?.(`alpha: ${error instanceof Error ? error.message : error}`))
        return out
      } finally { release?.() }
    }
    try { return this.o.resources ? await this.o.resources.run('local-image', input.signal, work) : await work() }
    catch (error) { rmSync(out, { force: true }); throw error }
  }

  private async run(args: string[], input: LocalImageInput) {
    input.signal.throwIfAborted()
    let tail = '', fraction = 0
    const output = (text: string) => {
      tail = (tail + text).slice(-8000)
      for (const line of text.split(/[\r\n]+/)) {
        const next = progressOf(line, fraction)
        if (next !== fraction) { fraction = next; input.progress?.(fraction) }
      }
    }
    const code = await (this.o.exec ?? this.spawn.bind(this))(args, output, input.signal)
    if (input.signal.aborted) throw input.signal.reason ?? new DOMException('已取消', 'AbortError')
    if (code === 0) { input.progress?.(1); return }
    this.o.log?.(`sd-cli exited ${code}: ${tail.slice(-2000)}`)
    throw Error(imageFailure(tail))
  }
  private spawn(args: string[], output: (text: string) => void, signal: AbortSignal) {
    return new Promise<number>((resolve, reject) => {
      const child = spawn(this.o.exe, args, { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
      const read = (chunk: Buffer) => output(chunk.toString('utf8'))
      child.stdout.on('data', read); child.stderr.on('data', read)
      const abort = () => { child.kill() }
      signal.addEventListener('abort', abort, { once: true })
      child.on('error', error => { signal.removeEventListener('abort', abort); this.o.log?.(`sd-cli: ${error.message}`); reject(Error('本地生图组件启动不了，请重新安装 TooDesktop')) })
      child.on('close', code => { signal.removeEventListener('abort', abort); resolve(code ?? -1) })
    })
  }
}
