import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { deflateSync } from 'node:zlib'
import { afterEach, describe, expect, it } from 'vitest'
import { Hold, imageArgs, imageFailure, imageFiles, imageSize, LocalImage, progressOf } from '../packages/ai/local-image.ts'
import { decodeRgba, encodeRgba, tightenAlpha, tightenPngAlpha } from '../packages/ai/png-alpha.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { classifyModel } from '../packages/ai/model-import.ts'

const dirs: string[] = []
const temp = () => { const d = mkdtempSync(join(tmpdir(), 'r060-')); dirs.push(d); return d }
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
const touch = (dir: string, name: string) => { mkdirSync(dir, { recursive: true }); writeFileSync(join(dir, name), 'x'); return join(dir, name) }
/** models/image as 一键下载 leaves it (Turbo Q4 tier). */
function downloaded(dir: string) {
  for (const n of ['qwen-image-2.1-turbo-Q4_K_M.gguf', 'Qwen3-VL-8B-Instruct-Q4_K_M.gguf', 'mmproj-F16.gguf', 'qwen_image_2.1_vae_bf16.safetensors']) touch(dir, n)
  return dir
}

describe('R060 local image generation', () => {
  it('tells the parts apart, from 一键下载 and from ComfyUI file names', () => {
    const d = downloaded(join(temp(), 'image'))
    const f = imageFiles(d)
    expect(f.dit).toMatch(/turbo-Q4_K_M\.gguf$/); expect(f.llm).toMatch(/Qwen3-VL-8B-Instruct-Q4_K_M\.gguf$/)
    expect(f.vision).toMatch(/mmproj-F16\.gguf$/); expect(f.vae).toMatch(/vae_bf16\.safetensors$/)
    const comfy = join(temp(), 'image')
    // The whole ComfyUI set, prompt enhancers included (they sort first and also contain qwen_image_2.1).
    for (const n of ['qwen3.5_9b_qwen_image_2.1_pe_i2i.int8_convrot.safetensors', 'qwen3.5_9b_qwen_image_2.1_pe_t2i.int8_convrot.safetensors', 'qwen_image_2.1_int8_convrot.safetensors', 'qwen3vl_8b_int8_convrot.safetensors', 'qwen_image_2.1_vae_bf16.safetensors']) touch(comfy, n)
    const c = imageFiles(comfy)
    expect(c.dit).toMatch(/[\\/]qwen_image_2\.1_int8_convrot\.safetensors$/); expect(c.llm).toMatch(/qwen3vl/); expect(c.vae).toMatch(/vae/); expect(c.vision).toBeUndefined()
    expect(imageFiles(join(temp(), 'none'))).toEqual({})
  })

  it('sizes pictures by aspect ratio: long side 1024 (1K) or 1536 (2K; 4K comes out as 2K), multiples of 32', () => {
    expect(imageSize('1:1', '1K')).toEqual({ width: 1024, height: 1024 })
    expect(imageSize('3:4', '2K')).toEqual({ width: 1152, height: 1536 })
    expect(imageSize('16:9', '4K')).toEqual({ width: 1536, height: 864 })
    expect(imageSize('9:16', '1K')).toEqual({ width: 576, height: 1024 })
    expect(imageSize('bad', '1K')).toEqual({ width: 1024, height: 1024 })
  })

  it('builds the stable-diffusion.cpp command: Turbo schedule, references with the vision part, transparent wording, small GPUs tile the decoder', () => {
    const files = { dit: 'a/qwen-image-2.1-turbo-Q4_K_M.gguf', llm: 'a/llm.gguf', vision: 'a/mmproj.gguf', vae: 'a/vae.safetensors' }
    const turbo = imageArgs(files, { prompt: ' 三视图 ', aspectRatio: '16:9', resolution: '1K', transparent: true, references: ['r1.png', 'r2.png'] }, 'out.png', { vramGb: 8, seed: 5 })
    expect(turbo).toEqual(expect.arrayContaining(['--sigmas', 'qwen-image-2.1-turbo', '--cfg-scale', '1.0', '--llm_vision', 'a/mmproj.gguf', '--offload-to-cpu', '--vae-tiling', '-o', 'out.png']))
    expect(turbo.filter(a => a === '-r')).toHaveLength(2)
    expect(turbo[turbo.indexOf('-p') + 1]).toBe('This is an RGBA image with transparency. 三视图 The image has alpha channel and the background is transparent. The character (skin, hair, white shirt, white socks and every white detail) is fully opaque; only the empty space around the character is transparent.')   // from references too: the model draws the transparency itself
    const cutout = imageArgs(files, { prompt: '立绘', aspectRatio: '9:16', resolution: '2K', transparent: true, references: [] }, 'out.png', { vramGb: 16 })
    expect(cutout[cutout.indexOf('-p') + 1]).toBe('This is an RGBA image with transparency. 立绘 The image has alpha channel and the background is transparent. The character (skin, hair, white shirt, white socks and every white detail) is fully opaque; only the empty space around the character is transparent.')
    expect(turbo.slice(turbo.indexOf('-W'), turbo.indexOf('-W') + 4)).toEqual(['-W', '1024', '-H', '576'])
    const base = imageArgs({ ...files, dit: 'a/qwen_image_2.1_int8_convrot.safetensors' }, { prompt: 'p', aspectRatio: '1:1', resolution: '1K', references: [] }, 'o.png', { vramGb: 24 })
    expect(base).toEqual(expect.arrayContaining(['--steps', '20', '--cfg-scale', '6.0']))
    expect(base).not.toContain('--llm_vision'); expect(base).not.toContain('--vae-tiling'); expect(base).not.toContain('--sigmas')
  })

  it('reads progress from sd-cli and words failures plainly', () => {
    let f = progressOf('[I] get_learned_condition completed, taking 6.78s', 0)
    expect(f).toBe(0.25)
    f = progressOf('  |=================>    | 4/8 -   4.75it/s - ETA 00:05', f)
    expect(f).toBeCloseTo(0.575)
    expect(progressOf('[I] decode_first_stage completed', f)).toBe(0.97)
    expect(progressOf('unrelated', 0.4)).toBe(0.4)
    expect(progressOf('  |#################      | 210/650 - 361.72MB/s', 0.25)).toBe(0.25)   // loading the model, not sampling
    expect(progressOf('  |====>    | 1/8 -   5.24s/it - ETA 00:36', 0.25)).toBeCloseTo(0.33125)
    expect(imageFailure('ggml_vulkan: ErrorOutOfDeviceMemory')).toContain('显存不够')
    expect(imageFailure("[E] tensor 'x' not in model metadata")).toContain('重新下载')
    expect(imageFailure('ggml_vulkan: vk::Queue::submit: ErrorDeviceLost')).toContain('显存不够')
    expect(imageFailure('ggml_vulkan: No devices found.')).toContain('显卡驱动')
    expect(imageFailure('???')).toContain('请重试')
  })

  it('says why it cannot run: no engine (ARM64), not enough GPU memory, models not downloaded', async () => {
    const root = temp(), exe = touch(root, 'sd-cli.exe'), dir = join(root, 'image')
    const make = (o: { exe?: string; vramGb?: number; downloading?: boolean }) => new LocalImage({ exe: o.exe ?? exe, dir, tmp: join(root, 'tmp'), hardware: async () => ({ vramGb: o.vramGb ?? 12 }), downloading: () => !!o.downloading })
    expect(await make({ exe: join(root, 'none.exe') }).status()).toEqual({ ready: false, note: '这台电脑暂不支持本地生图', canDownload: false })
    expect(await make({ vramGb: 6 }).status()).toEqual({ ready: false, note: '这台电脑显存不够，本地生图至少要 8 GB', canDownload: false })
    expect(await make({}).status()).toEqual({ ready: false, note: '本地还没下载生图模型', canDownload: true })
    expect(await make({ downloading: true }).status()).toEqual({ ready: false, note: '本地生图模型正在下载', canDownload: false })
    downloaded(dir)
    expect(await make({}).status()).toEqual({ ready: true })
    await expect(make({ vramGb: 6 }).generate({ prompt: 'p', aspectRatio: '1:1', resolution: '1K', references: [], signal: new AbortController().signal })).rejects.toThrow('显存不够')
  })

  it('generates in the shared GPU queue after freeing the other local models, reports progress and tightens a transparent picture', async () => {
    const root = temp(), dir = downloaded(join(root, 'image')), ref = touch(root, 'ref.png')
    const order: string[] = [], progress: number[] = [], seen: string[][] = []
    const resources = new InferenceResources()
    resources.register('qwen', async () => { order.push('release qwen') })
    await resources.run('qwen', new AbortController().signal, async () => { order.push('qwen') })
    const soft = Buffer.alloc(2 * 1 * 4); soft.set([10, 20, 30, 100, 40, 50, 60, 220])
    const image = new LocalImage({
      exe: touch(root, 'sd-cli.exe'), dir, tmp: join(root, 'tmp'), hardware: async () => ({ vramGb: 12 }), resources, free: () => { order.push('free'); return () => { order.push('release') } },
      exec: async (args, output) => {
        order.push('draw'); seen.push(args)
        output('[I] get_learned_condition completed\n'); output('  |====>   | 8/8 - 4.7it/s\r'); output('[I] decode_first_stage completed\n')
        writeFileSync(args[args.indexOf('-o') + 1], encodeRgba(2, 1, soft))
        return 0
      },
    })
    const fromRef = await image.generate({ prompt: 'full body', aspectRatio: '3:4', resolution: '1K', transparent: true, references: [ref], signal: new AbortController().signal })
    expect([...decodeRgba(readFileSync(fromRef))!.pixels]).toEqual([10, 20, 30, 72, 40, 50, 60, 255])   // drawn from a reference: alpha tightened the same way
    expect(order).toEqual(['qwen', 'release qwen', 'free', 'draw', 'release'])   // waits for the GPU queue, holds the local models while drawing
    order.length = 0
    const out = await image.generate({ prompt: 'full body', aspectRatio: '3:4', resolution: '1K', transparent: true, references: [], signal: new AbortController().signal, progress: f => progress.push(f) })
    expect(order).toEqual(['free', 'draw', 'release'])
    expect(seen[0]).toEqual(expect.arrayContaining(['-r', ref, '--llm_vision']))
    expect(progress.at(-1)).toBe(1); expect(progress[0]).toBe(0.25)
    expect([...decodeRgba(readFileSync(out))!.pixels]).toEqual([10, 20, 30, 72, 40, 50, 60, 255])
  })

  it('fails in words, cleans up, and stops when cancelled', async () => {
    const root = temp(), dir = downloaded(join(root, 'image'))
    const base = { exe: touch(root, 'sd-cli.exe'), dir, tmp: join(root, 'tmp'), hardware: async () => ({ vramGb: 12 }) }
    const input = (signal: AbortSignal) => ({ prompt: 'p', aspectRatio: '1:1', resolution: '1K' as const, references: [] as string[], signal })
    const oom = new LocalImage({ ...base, exec: async (_args, output) => { output('ggml_vulkan: ErrorOutOfDeviceMemory'); return 1 } })
    await expect(oom.generate(input(new AbortController().signal))).rejects.toThrow('显存不够，关掉其他占用显卡的程序后再试')
    const noRef = new LocalImage({ ...base, dir: join(root, 'other'), exec: async () => 0 })
    for (const n of ['qwen-image-2.1-turbo-Q4_K_M.gguf', 'Qwen3-VL-8B-Instruct-Q4_K_M.gguf', 'qwen_image_2.1_vae_bf16.safetensors']) touch(join(root, 'other'), n)
    await expect(noRef.generate({ ...input(new AbortController().signal), references: [touch(root, 'r.png')] })).rejects.toThrow('照参考图画还缺一个模型文件')
    const controller = new AbortController()
    const slow = new LocalImage({ ...base, exec: (_args, _output, signal) => new Promise(resolve => signal.addEventListener('abort', () => resolve(-1))) })
    const running = slow.generate(input(controller.signal))
    setTimeout(() => controller.abort(new DOMException('已取消', 'AbortError')), 20)
    await expect(running).rejects.toThrow('已取消')
    expect(existsSync(join(root, 'tmp')) ? readdirSync(join(root, 'tmp')) : []).toEqual([])
  })

  it('holds the local models while pictures are drawn: nested holds, waiting until the last one is released', async () => {
    const hold = new Hold(), log: string[] = []
    expect(hold.held).toBe(false); await hold.wait()
    const a = hold.take(), b = hold.take()
    const waiting = hold.wait().then(() => log.push('chat goes on'))
    a(); a(); await Promise.resolve(); expect(log).toEqual([]); expect(hold.held).toBe(true)
    b(); await waiting
    expect(log).toEqual(['chat goes on']); expect(hold.held).toBe(false)
  })

  it('puts dragged-in image model files into models/image, not the chat model folder', () => {
    expect(classifyModel('C:/d/qwen-image-2.1-turbo-Q4_K_M.gguf', false)).toEqual({ kind: 'image', extract: false })
    expect(classifyModel('C:/d/Qwen3-VL-8B-Instruct-Q4_K_M.gguf', false)).toEqual({ kind: 'image', extract: false })
    expect(classifyModel('C:/d/mmproj-F16.gguf', false)).toEqual({ kind: 'image', extract: false })
    expect(classifyModel('C:/d/qwen_image_2.1_vae_bf16.safetensors', false)).toEqual({ kind: 'image', extract: false })
    expect(classifyModel('C:/d/mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf', false)).toEqual({ kind: 'tts', extract: false })
    expect(classifyModel('C:/d/Qwen3.5-9B-Q4_K_M.gguf', false)).toEqual({ kind: 'llm', extract: false })
  })
})

describe('R060 PNG alpha', () => {
  /** A PNG whose rows use filters 1–4 (as stb / libpng write them), to check decoding undoes each. */
  function filteredPng(width: number, height: number, pixels: Buffer) {
    const stride = width * 4, raw = Buffer.alloc((stride + 1) * height)
    for (let y = 0; y < height; y++) {
      const type = (y % 4) + 1; raw[y * (stride + 1)] = type
      for (let x = 0; x < stride; x++) {
        const v = pixels[y * stride + x], a = x >= 4 ? pixels[y * stride + x - 4] : 0, b = y ? pixels[(y - 1) * stride + x] : 0, c = x >= 4 && y ? pixels[(y - 1) * stride + x - 4] : 0
        const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c)
        const pred = type === 1 ? a : type === 2 ? b : type === 3 ? (a + b) >> 1 : pa <= pb && pa <= pc ? a : pb <= pc ? b : c
        raw[y * (stride + 1) + 1 + x] = (v - pred) & 0xff
      }
    }
    const png = encodeRgba(width, height, Buffer.alloc(stride * height))
    const ihdr = png.subarray(8, 8 + 25), iend = png.subarray(png.length - 12)
    const idat = deflateSync(raw), head = Buffer.alloc(8); head.writeUInt32BE(idat.length, 0); head.write('IDAT', 4, 'ascii')
    return Buffer.concat([png.subarray(0, 8), ihdr, head, idat, Buffer.alloc(4), iend])   // decodeRgba does not check CRCs
  }
  it('decodes every row filter and round-trips', () => {
    const pixels = Buffer.from(Array.from({ length: 5 * 4 * 4 }, (_, i) => (i * 37 + 11) & 0xff))
    expect(decodeRgba(filteredPng(5, 4, pixels))!.pixels.equals(pixels)).toBe(true)
    const again = decodeRgba(encodeRgba(5, 4, pixels))!
    expect([again.width, again.height]).toEqual([5, 4]); expect(again.pixels.equals(pixels)).toBe(true)
  })
  it('decodes 8-bit RGB pictures as opaque RGBA', () => {
    const rgba = encodeRgba(2, 1, Buffer.from([1, 2, 3, 255, 4, 5, 6, 255]))
    const raw = deflateSync(Buffer.from([0, 1, 2, 3, 4, 5, 6]))
    const ihdr = Buffer.from(rgba.subarray(8, 33)); ihdr[8 + 9] = 2
    const head = Buffer.alloc(8); head.writeUInt32BE(raw.length, 0); head.write('IDAT', 4, 'ascii')
    const rgb = Buffer.concat([rgba.subarray(0, 8), ihdr, head, raw, Buffer.alloc(4), rgba.subarray(rgba.length - 12)])
    const d = decodeRgba(rgb)!
    expect(d.alpha).toBe(false); expect([...d.pixels]).toEqual([1, 2, 3, 255, 4, 5, 6, 255])
  })
  it('stretches alpha: below 64 clear, above 192 solid, colour untouched; leaves other PNG kinds alone', async () => {
    const px = Buffer.from([1, 2, 3, 0, 1, 2, 3, 64, 1, 2, 3, 128, 1, 2, 3, 192, 1, 2, 3, 250])
    tightenAlpha(px)
    expect([3, 7, 11, 15, 19].map(i => px[i])).toEqual([0, 0, 128, 255, 255])
    expect(px[0]).toBe(1)
    const dir = temp(), rgb = join(dir, 'rgb.png')
    const png = encodeRgba(1, 1, Buffer.from([1, 2, 3, 4])); png[8 + 8 + 9] = 2   // colour type 2 (RGB)
    writeFileSync(rgb, png)
    expect(await tightenPngAlpha(rgb)).toBe(false)
  })
})
