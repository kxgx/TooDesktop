import { createHash } from 'node:crypto'
import { existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
import { downloadFailure, LocalModelDownloads, localModelItems, planDownloads, recommendedDownloads, type LocalModelItem } from '../packages/ai/model-download.ts'
import type { TulingDownloadState } from '../packages/contracts/tuling.ts'

const dirs: string[] = []
const temp = () => { const d = mkdtempSync(join(tmpdir(), 'r048-')); dirs.push(d); return d }
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
const sha = (b: Buffer) => createHash('sha256').update(b).digest('hex')
const ids = (items: LocalModelItem[]) => items.map(i => i.id)

describe('R048 one-click local models', () => {
  it('pins every file to public HTTPS with a size and sha256; GGUFs come from ModelScope', () => {
    for (const item of localModelItems) {
      expect(item.bytes).toBeGreaterThan(1024 ** 2)
      expect(item.sha256).toMatch(/^[0-9a-f]{64}$/)
      expect(item.urls.length).toBeGreaterThan(0)
      for (const url of item.urls) expect(new URL(url).protocol).toBe('https:')
      if (item.file.endsWith('.gguf')) expect(new URL(item.urls[0]).hostname).toBe('modelscope.cn')
    }
  })

  it('picks the chat model by GPU memory, Qwen3-TTS with a GPU, the backup voice without, and skips what is in place', () => {
    const image = { image: true }
    expect(ids(recommendedDownloads(24, image))).toEqual(['llm-35b', 'asr', 'tts-model', 'tts-mmproj'])
    expect(ids(recommendedDownloads(12, image))).toEqual(['llm-9b', 'asr', 'tts-model', 'tts-mmproj'])
    expect(ids(recommendedDownloads(4, {}))).toEqual(['llm-4b', 'asr', 'voice'])
    expect(ids(recommendedDownloads(0, {}))).toEqual(['llm-4b', 'asr', 'voice'])
    expect(ids(recommendedDownloads(24, { llm: true, asr: true, tts: true, image: true }))).toEqual([])
    expect(ids(recommendedDownloads(4, { llm: true, asr: true, voice: true }))).toEqual([])
  })

  it('R060: adds the image models by GPU memory (8 GB and up), Turbo denoiser and text encoder in the tier that fits', () => {
    expect(ids(recommendedDownloads(24, { llm: true, asr: true, tts: true }))).toEqual(['image-dit-q8', 'image-llm-q8', 'image-vision', 'image-vae'])
    expect(ids(recommendedDownloads(12, { llm: true, asr: true, tts: true }))).toEqual(['image-dit-q5', 'image-llm-q4', 'image-vision', 'image-vae'])
    expect(ids(recommendedDownloads(8, { llm: true, asr: true, tts: true }))).toEqual(['image-dit-q4', 'image-llm-q4', 'image-vision', 'image-vae'])
    expect(ids(recommendedDownloads(6, { llm: true, asr: true, tts: true }))).toEqual([])
    const sizes = (vram: number) => recommendedDownloads(vram, { llm: true, asr: true, tts: true }).reduce((n, i) => n + i.bytes, 0) / 1e9
    expect(sizes(24)).toBeCloseTo(18.18, 1); expect(sizes(12)).toBeCloseTo(12.25, 1); expect(sizes(8)).toBeCloseTo(11.06, 1)
    for (const item of localModelItems.filter(i => i.kind === 'image')) expect(new URL(item.urls[0]).hostname).toBe('modelscope.cn')
  })

  it('plans sizes from what is here already: a finished file counts whole, a .partial counts what it has', async () => {
    const dir = temp(), items = recommendedDownloads(24, { image: true })
    mkdirSync(join(dir, 'tts'), { recursive: true })
    writeFileSync(join(dir, 'tts', 'mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf.partial'), Buffer.alloc(1000))
    const plan = await planDownloads(dir, items)
    const total = items.reduce((n, i) => n + i.bytes, 0)
    expect(plan.totalBytes).toBe(total)
    expect(plan.remainingBytes).toBe(total - 1000)
    expect(plan.rows.find(r => r.id === 'tts-mmproj')?.have).toBe(1000)
    expect(plan.rows.find(r => r.id === 'asr')?.source).toBe('github.com')
    expect(plan.needBytes).toBeGreaterThan(plan.remainingBytes)
    expect(plan.freeBytes).toBeGreaterThan(0)
    expect((await planDownloads(dir, [])).enough).toBe(true)
  })

  it('downloads, checks and installs: chat model becomes the one in use, an archive is extracted and removed, a GitHub failure does not stop the rest', async () => {
    const dir = temp()
    const llm = Buffer.from('GGUF' + 'x'.repeat(4000)), archive = Buffer.from('BZh9' + 'y'.repeat(3000))
    const items: LocalModelItem[] = [
      { id: 'llm-test', kind: 'llm', file: 'test-chat.gguf', bytes: llm.length, sha256: sha(llm), license: 'MIT', urls: ['https://modelscope.cn/test-chat.gguf'] },
      { id: 'asr-test', kind: 'asr', file: 'sherpa-onnx-funasr-test.tar.bz2', bytes: archive.length, sha256: sha(archive), license: 'MIT', archive: true, urls: ['https://modelscope.cn/asr.tar.bz2'] },
      { id: 'voice-test', kind: 'voice', file: 'vits-melo-test.tar.bz2', bytes: 50, sha256: '0'.repeat(64), license: 'MIT', archive: true, urls: ['https://github.com/voice.tar.bz2'] },
    ]
    const states: TulingDownloadState[] = [], extracted: string[] = [], installed: string[][] = [], reported: unknown[] = []
    const fetch = (async (url: string) => {
      if (String(url).includes('github.com')) throw new TypeError('fetch failed', { cause: { code: 'ECONNRESET' } })
      const body = String(url).endsWith('gguf') ? llm : archive
      return new Response(body, { status: 200, headers: { 'content-length': String(body.length) } })
    }) as typeof globalThis.fetch
    let finished!: () => void
    const done = new Promise<void>(resolve => { finished = resolve })
    const downloads = new LocalModelDownloads({
      modelsDir: dir, options: { fetch, attemptsPerSource: 1 },
      extract: async (file, into) => { extracted.push(file); mkdirSync(join(into, 'sherpa-onnx-funasr-test'), { recursive: true }); writeFileSync(join(into, 'sherpa-onnx-funasr-test', 'model.onnx'), 'onnx') },
      changed: state => states.push(state),
      installed: async kinds => { installed.push([...kinds].sort()); finished() },
      report: error => reported.push(error),
    })
    downloads.start(items)
    expect(downloads.running).toBe(true)
    await done
    const last = states.at(-1)!
    expect(last.phase).toBe('failed')
    expect(last.rows.map(r => r.state)).toEqual(['done', 'done', 'failed'])
    expect(last.rows[2].error).toBe('备用声音暂时下不了（连不上 GitHub），可以先打字聊天；网络好了点「重试」')
    expect(readFileSync(join(dir, 'llm', 'test-chat.gguf')).equals(llm)).toBe(true)
    expect(JSON.parse(readFileSync(join(dir, 'llm', 'selected.json'), 'utf8')).file).toBe('test-chat.gguf')
    expect(existsSync(join(dir, 'asr', 'sherpa-onnx-funasr-test', 'model.onnx'))).toBe(true)
    expect(existsSync(join(dir, '.downloads', 'sherpa-onnx-funasr-test.tar.bz2'))).toBe(false)
    expect(extracted).toHaveLength(1)
    expect(installed).toEqual([['asr', 'llm']])
    expect(reported).toHaveLength(1)
  })

  it('pauses without losing the downloaded part and resumes from it', async () => {
    const dir = temp(), data = Buffer.from('GGUF' + 'z'.repeat(200_000))
    const item: LocalModelItem = { id: 'llm-test', kind: 'llm', file: 'slow.gguf', bytes: data.length, sha256: sha(data), license: 'MIT', urls: ['https://modelscope.cn/slow.gguf'] }
    const ranges: string[] = []
    const fetch = (async (_url: string, init?: RequestInit) => {
      const range = new Headers(init?.headers).get('range') ?? ''; ranges.push(range)
      const offset = Number(/bytes=(\d+)-/.exec(range)?.[1] ?? 0)
      const signal = init?.signal
      let sent = offset, cancelled = false
      const body = new ReadableStream({
        pull(c) {
          return new Promise<void>(resolve => setTimeout(() => {
            if (!cancelled && !signal?.aborted) { const end = Math.min(sent + 20_000, data.length); c.enqueue(data.subarray(sent, end)); sent = end; if (sent >= data.length) c.close() }
            resolve()
          }, 20))
        },
        cancel() { cancelled = true },
      })
      return offset ? new Response(body, { status: 206, headers: { 'content-range': `bytes ${offset}-${data.length - 1}/${data.length}` } }) : new Response(body, { status: 200, headers: { 'content-length': String(data.length) } })
    }) as typeof globalThis.fetch
    const states: TulingDownloadState[] = []
    let settle!: () => void, waiting = new Promise<void>(r => { settle = r })
    const downloads = new LocalModelDownloads({ modelsDir: dir, options: { fetch, attemptsPerSource: 1 }, extract: async () => {}, changed: s => { states.push(s); if (s.phase !== 'running') settle() }, installed: async () => {}, report: () => {} })
    downloads.start([item])
    await new Promise(r => setTimeout(r, 90))
    downloads.pause()
    await waiting
    expect(states.at(-1)!.phase).toBe('paused')
    const partial = join(dir, 'llm', 'slow.gguf.partial')
    const kept = statSync(partial).size
    expect(kept).toBeGreaterThan(0)
    expect(kept).toBeLessThan(data.length)
    expect(states.at(-1)!.rows[0].have).toBe(kept)
    waiting = new Promise<void>(r => { settle = r })
    downloads.start([item])
    await waiting
    expect(states.at(-1)!.phase).toBe('done')
    expect(ranges.at(-1)).toBe(`bytes=${kept}-`)
    expect(readFileSync(join(dir, 'llm', 'slow.gguf')).equals(data)).toBe(true)
  })

  it('says what to do in plain words', () => {
    const modelscope = localModelItems.find(i => i.id === 'llm-4b')!, github = localModelItems.find(i => i.id === 'asr')!
    expect(downloadFailure(Error('本地模型所在磁盘空间不足'), modelscope)).toContain('磁盘空间不够')
    expect(downloadFailure(Error('x 下载未完成（github.com / ECONNRESET）'), github)).toContain('语音识别暂时下不了')
    expect(downloadFailure(Error('x 下载未完成（modelscope.cn / IDLE_TIMEOUT）'), modelscope)).toContain('已下的部分会保留')
  })
})
