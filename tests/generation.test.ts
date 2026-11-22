import { afterEach, describe, expect, it, vi } from 'vitest'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { GenerationBackend, GenerationInput } from '../packages/generation/backend.ts'
import { GenerationCleanupError } from '../packages/generation/backend.ts'
import { compileH3Project, createGenerationProject, orderedGenerationInputs } from '../packages/generation/project.ts'
import { GenerationService } from '../packages/generation/service.ts'
import { Store } from '../packages/core/store.ts'
import { ComfyUIGenerationBackend } from '../packages/integrations/comfyui-generation.ts'
import { H3ModelRepository } from '../packages/generation/model-repository.ts'
import { compileComfyH3Workflow, h3CanvasForRatio, h3Frames } from '../packages/generation/comfy-workflow.ts'

const roots: string[] = [], stores: Store[] = []
afterEach(() => { for (const store of stores.splice(0)) store.close(); for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true }) })
function setup() { const root = mkdtempSync(join(tmpdir(), 'too-generation-')); roots.push(root); const store = new Store(join(root, 'data')); stores.push(store); return { root, store } }
const mediaInfo = { width: 1280, height: 720, durationMs: 6000, thumbnail: Buffer.from('thumbnail') }

describe('H3 generation canvas', () => {
  it('offers a reminder without aborting, snoozes waiting, clears on real progress, and drains on cancellation', async () => {
    vi.useFakeTimers()
    try {
      const { store } = setup(), diagnostics = vi.fn()
      let report!: Parameters<GenerationBackend['run']>[2], observedSignal!: AbortSignal
      const backend: GenerationBackend = {
        async status() { return { status: 'ready', label: 'local', detail: '', endpoint: 'http://127.0.0.1:8189', packages: [{ id: 'test', name: 'test', version: '1', model: 'MiniMax-H3', variants: ['fl2va'], active: true }] } },
        async activate() { return this.status() },
        async run(_id, _input, progress, signal) { report = progress; observedSignal = signal; progress({ progress: 0.12, stage: '采样' }); await new Promise<void>((_resolve, reject) => signal.addEventListener('abort', () => reject(signal.reason), { once: true })); throw Error('unreachable') },
        async close() {}
      }
      const service = new GenerationService(store, backend, () => {}, async () => { throw Error('No output expected') }, diagnostics)
      const project = createGenerationProject(), node = project.nodes.find(item => item.kind === 'h3-generate')!; node.prompt = 'test'
      const job = await service.submit(project, node.id)
      await vi.advanceTimersByTimeAsync(0)
      await vi.advanceTimersByTimeAsync(600_000)
      const warning = service.snapshot().attention!
      expect(warning.jobId).toBe(job.id); expect(observedSignal.aborted).toBe(false)
      service.continueWaiting(job.id, warning.detectedAt)
      expect(service.snapshot().attention).toBeUndefined()
      await vi.advanceTimersByTimeAsync(600_000)
      expect(service.snapshot().attention).toBeDefined()
      report({ progress: 0.12, stage: '采样', activity: true })
      expect(service.snapshot().attention).toBeUndefined()
      await vi.advanceTimersByTimeAsync(180_000)
      expect(service.snapshot().attention).toBeDefined()
      await service.cancel(job.id)
      await vi.advanceTimersByTimeAsync(0)
      expect(observedSignal.aborted).toBe(true); expect(service.snapshot().attention).toBeUndefined()
      expect(store.generationJobs()[0].state).toBe('cancelled')
      await service.close()
      expect(vi.getTimerCount()).toBe(0)
      expect(diagnostics.mock.calls.some(call => call[0] === 'warn')).toBe(true)
    } finally { vi.useRealTimers() }
  })
  it('keeps visible reference numbering in execution order even when edges were created in reverse', async () => {
    const {root,store}=setup(), imagePath=join(root,'reference.png'); writeFileSync(imagePath,'image')
    const first=await store.importFile(imagePath,async()=>({...mediaInfo,durationMs:null}))
    const secondPath=join(root,'second.png'); writeFileSync(secondPath,'another image')
    const second=await store.importFile(secondPath,async()=>({...mediaInfo,durationMs:null}))
    const project=createGenerationProject(), generator=project.nodes.find(node=>node.kind==='h3-generate')!
    generator.variant='ref2va'; generator.prompt='保留图片1的外观和图片2的场景'
    const sources=[first,second].map(asset=>({id:crypto.randomUUID(),kind:'image-reference' as const,position:{x:0,y:0},assetId:asset.id}))
    project.nodes.push(...sources)
    project.edges.push(...[...sources].reverse().map(node=>({id:crypto.randomUUID(),source:node.id,target:generator.id})))
    const visible=orderedGenerationInputs(project,generator.id).filter(item=>item.source.kind==='image-reference').map(item=>item.source.id)
    expect(visible).toEqual(sources.map(node=>node.id))
    expect(compileH3Project(project,generator.id,id=>store.asset(id)).references.map(reference=>reference.assetId)).toEqual([first.id,second.id])
  })
  it('preserves legacy canvas sizes and binds explicit resolution to both native model workflows', () => {
    expect(h3CanvasForRatio('16:9')).toEqual({ width: 1344, height: 768 })
    expect(h3CanvasForRatio('21:9')).toEqual({ width: 1536, height: 672 })
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.prompt = 'resolution check'
    for (const variant of ['fl2va', 'ref2va'] as const) for (const resolution of ['512p', '768p', '1024p'] as const) for (const aspectRatio of ['16:9', '9:16', '1:1'] as const) {
      generator.variant = variant; generator.resolution = resolution; generator.aspectRatio = aspectRatio
      const compiled = compileH3Project(project, generator.id, () => { throw Error('no references') })
      expect(compiled.resolution).toBe(resolution)
      const dimensions = h3CanvasForRatio(aspectRatio, resolution)
      expect(Math.min(dimensions.width, dimensions.height)).toBe(Number(resolution.slice(0, -1)))
      expect(dimensions.width % 32).toBe(0); expect(dimensions.height % 32).toBe(0)
      const raw = JSON.parse(readFileSync(join(process.cwd(), 'resources/generation-packages/minimax-h3-native/workflows', `${variant}.json`), 'utf8'))
      const workflow = compileComfyH3Workflow(raw, { ...compiled, references: [] }, { image: [], video: [], audio: [] })
      const native = Object.values(workflow).find(node => node.class_type === (variant === 'fl2va' ? 'MiniMaxH3ImageToVideo' : 'MiniMaxH3ReferenceToVideo'))!
      expect(native.inputs).toMatchObject(dimensions)
    }
    delete generator.resolution
    const {store}=setup(); store.saveGenerationProject(project)
    expect(compileH3Project(store.generationProject(project.id), generator.id, () => { throw Error('no references') }).resolution).toBeUndefined()
    generator.resolution = '1024p'; store.saveGenerationProject(project)
    expect(store.generationProject(project.id).nodes.find(node => node.kind === 'h3-generate')).toMatchObject({resolution:'1024p'})
  })

  it('compiles native H3 API workflows and materializes multimodal reference nodes', () => {
    const packageRoot = join(process.cwd(), 'resources', 'generation-packages', 'minimax-h3-native', 'workflows')
    const baseInput: GenerationInput = { projectId: crypto.randomUUID(), nodeId: crypto.randomUUID(), prompt: '人物走进雨中，保留环境声', variant: 'fl2va', durationSeconds: 4, aspectRatio: '21:9', seed: 42, references: [] }
    const fl2va = compileComfyH3Workflow(JSON.parse(readFileSync(join(packageRoot, 'fl2va.json'), 'utf8')), baseInput, { image: [], video: [], audio: [] })
    expect(Object.values(fl2va).filter(node => node.class_type === 'LoadImage')).toHaveLength(0)
    expect(Object.values(fl2va).find(node => node.class_type === 'MiniMaxH3ImageToVideo')?.inputs).toMatchObject({ prompt: baseInput.prompt, width: 1536, height: 672, length: 107 })
    expect(h3CanvasForRatio('16:9')).toEqual({ width: 1344, height: 768 })
    expect(h3Frames(15)).toBe(362)

    const refInput: GenerationInput = { ...baseInput, variant: 'ref2va', aspectRatio: '16:9', references: [
      { kind: 'image', assetId: crypto.randomUUID(), role: 'reference', path: 'ignored-image' },
      { kind: 'video', assetId: crypto.randomUUID(), path: 'ignored-video' },
      { kind: 'audio', assetId: crypto.randomUUID(), path: 'ignored-audio' }
    ] }
    const ref2va = compileComfyH3Workflow(JSON.parse(readFileSync(join(packageRoot, 'ref2va.json'), 'utf8')), refInput, { image: ['job/face.png'], video: ['job/motion.mp4'], audio: ['job/voice.wav'] })
    const generator = Object.values(ref2va).find(node => node.class_type === 'MiniMaxH3ReferenceToVideo')!
    const videoLoader = Object.entries(ref2va).find(([, node]) => node.class_type === 'LoadVideo')!
    const components = Object.entries(ref2va).find(([, node]) => node.class_type === 'GetVideoComponents')!
    expect(videoLoader[1].inputs.file).toBe('job/motion.mp4')
    expect(components[1].inputs.video).toEqual([videoLoader[0], 0])
    const prepared = Object.entries(ref2va).find(([, node]) => node.class_type === 'TooDesktopReferenceVideo')!
    expect(prepared[1].inputs).toEqual({images:[components[0],0], audio:[components[0],1], fps:[components[0],2], max_frames:107})
    expect(generator.inputs['ref_videos.ref_video_0']).toEqual([prepared[0], 0])
    expect(generator.inputs['ref_video_audios.ref_video_audio_0']).toEqual([prepared[0], 1])
    expect(Object.values(ref2va).find(node => node.class_type === 'LoadAudio')?.inputs.audio).toBe('job/voice.wav')
    expect(() => compileComfyH3Workflow({}, refInput, {image:[],video:[],audio:[]})).toThrow('参考素材传入数量不一致')
  })

  it('persists semantic nodes without exposing ComfyUI node ids and validates H3 modes', async () => {
    const { root, store } = setup(), imagePath = join(root, 'first.png'); writeFileSync(imagePath, 'image')
    const image = await store.importFile(imagePath, async () => ({ ...mediaInfo, durationMs: null }))
    const project = createGenerationProject('人像测试'), prompt = project.nodes.find(node => node.kind === 'prompt')!, generator = project.nodes.find(node => node.kind === 'h3-generate')!
    if (prompt.kind !== 'prompt' || generator.kind !== 'h3-generate') throw new Error('invalid fixture')
    prompt.text = '人物回头看向镜头，环境声自然'
    const reference = { id: crypto.randomUUID(), kind: 'image-reference' as const, position: { x: 80, y: 320 }, assetId: image.id, role: 'first-frame' as const }
    project.nodes.push(reference); project.edges.push({ id: crypto.randomUUID(), source: reference.id, target: generator.id })
    const compiled = compileH3Project(project, generator.id, id => store.asset(id))
    expect(compiled).toMatchObject({ prompt: prompt.text, variant: 'fl2va', references: [{ kind: 'image', assetId: image.id, role: 'first-frame' }] })
    store.saveGenerationProject(project)
    const reopened = new Store(store.root); stores.push(reopened)
    expect(reopened.generationProject(project.id).nodes).toEqual(project.nodes)
    expect(JSON.stringify(reopened.generationProject(project.id))).not.toContain('class_type')
    generator.variant = 'ref2va'
    const audioPath = join(root, 'voice.wav'); writeFileSync(audioPath, 'audio')
    const audio = await store.importFile(audioPath, async () => ({ width: 0, height: 0, durationMs: 4000, thumbnail: Buffer.from('waveform') }))
    const audioNode = { id: crypto.randomUUID(), kind: 'audio-reference' as const, position: { x: 90, y: 450 }, assetId: audio.id }
    project.nodes = project.nodes.filter(node => node.id !== reference.id); project.edges = project.edges.filter(edge => edge.source !== reference.id)
    project.nodes.push(audioNode); project.edges.push({ id: crypto.randomUUID(), source: audioNode.id, target: generator.id })
    expect(() => compileH3Project(project, generator.id, id => store.asset(id))).toThrow('音频参考需要同时连接图片或视频')
  })

  it('queues a real backend result and imports it into the shared asset library', async () => {
    const { root, store } = setup(), output = join(root, 'h3-output.mp4'); writeFileSync(output, 'generated video')
    const backend: GenerationBackend = {
      async status() { return { status: 'ready', label: 'ready', detail: 'local', endpoint: 'http://127.0.0.1:8188', activePackageId: 'h3-test', packages: [{ id: 'h3-test', name: 'H3 Test', version: '1', model: 'MiniMax-H3', variants: ['fl2va'], active: true }] } },
      async activate() { return this.status() },
      async run(_jobId: string, _input: GenerationInput, progress) { progress({ progress: 0.5, stage: '本地生成' }); return { path: output, disposable: true } },
      async close() {}
    }
    const service = new GenerationService(store, backend, () => {}, path => store.importFile(path, async () => mediaInfo, 'generated'))
    const project = createGenerationProject(), prompt = project.nodes.find(node => node.kind === 'prompt')!, generator = project.nodes.find(node => node.kind === 'h3-generate')!
    if (prompt.kind !== 'prompt' || generator.kind !== 'h3-generate') throw new Error('invalid fixture')
    prompt.text = '窗边的猫轻轻摆动尾巴'
    const queued = await service.submit(project, generator.id)
    for (let index = 0; index < 100 && !['succeeded', 'failed'].includes(store.generationJobs().find(job => job.id === queued.id)?.state || ''); index++) await new Promise(resolve => setTimeout(resolve, 10))
    const completed = store.generationJobs().find(job => job.id === queued.id)!
    expect(completed.state).toBe('succeeded')
    expect(store.asset(completed.outputAssetId!)).toMatchObject({ source: 'generated', kind: 'video' })
    expect(existsSync(output)).toBe(false)
    await service.close()
  })

  it('treats an absent package directory as missing rather than a working AI service', async () => {
    const { root } = setup(), backend = new ComfyUIGenerationBackend(join(root, 'generation'))
    await expect(backend.status()).resolves.toMatchObject({ status: 'missing', packages: [] })
    await backend.close()
  })

  it('freezes submission inputs, rejects concurrent duplicate requests and waits for cleanup on cancellation', async () => {
    const { root, store } = setup(), path = join(root, 'late.mp4'); writeFileSync(path, 'late result')
    let releaseStatus!: () => void, releaseRun!: () => void
    const statusGate = new Promise<void>(resolve => { releaseStatus = resolve }), runGate = new Promise<void>(resolve => { releaseRun = resolve })
    const backend: GenerationBackend = {
      async status() { await statusGate; return { status: 'ready', label: 'local', detail: '', endpoint: 'http://127.0.0.1:8189', packages: [{ id: 'test', name: 'test', version: '2', model: 'MiniMax-H3', variants: ['fl2va'], active: true }] } },
      async activate() { return this.status() },
      async run(_id, _input, progress) { await runGate; progress({ progress: 1, stage: 'late update' }); return { path, disposable: true } }, async close() {}
    }
    const importOutput = vi.fn(async () => { throw Error('Cancelled output must not be imported') })
    const service = new GenerationService(store, backend, () => {}, importOutput)
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.prompt = 'original frozen prompt'
    const submission = service.submit(project, generator.id)
    generator.prompt = 'edited later'
    await expect(service.submit(project, generator.id)).rejects.toThrow('已有生成任务')
    releaseStatus(); const job = await submission
    expect(store.generationJobs()[0].input?.prompt).toBe('original frozen prompt')
    expect(store.generationJobs()[0].package).toEqual({ id: 'test', version: '2' })
    expect(() => service.save(project)).toThrow('输入已锁定')
    expect(() => service.save({ ...project, nodes: [], edges: [] })).toThrow('先取消')
    expect(JSON.stringify(store.generationJobs()[0])).not.toContain(root)
    await service.cancel(job.id); await service.cancel(job.id)
    expect(store.generationJobs()[0].state).toBe('cancelling')
    releaseRun()
    await vi.waitFor(() => expect(store.generationJobs()[0].state).toBe('cancelled'))
    expect(importOutput).not.toHaveBeenCalled(); expect(existsSync(path)).toBe(false)
    expect(store.generationJobs()[0].outputAssetId).toBeUndefined()
    await service.close()
  })

  it('reports a failed engine cleanup as a failure rather than a successful cancellation', async () => {
    const { store } = setup(), diagnostics = vi.fn()
    const backend: GenerationBackend = {
      async status() { return { status: 'ready', label: 'local', detail: '', endpoint: 'http://127.0.0.1:8189', packages: [{ id: 'test', name: 'test', version: '1', model: 'MiniMax-H3', variants: ['fl2va'], active: true }] } },
      async activate() { return this.status() },
      async run(_id, _input, progress, signal) {
        progress({ progress: 0.03, stage: '启动引擎' }); progress({ progress: 0.1, stage: '等待生成引擎执行' })
        await new Promise<void>(resolve => signal.addEventListener('abort', () => resolve(), { once: true }))
        throw new GenerationCleanupError(new Error('process did not exit'))
      }, async close() {}
    }
    const service = new GenerationService(store, backend, () => {}, async () => { throw Error('must not import') }, diagnostics)
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.prompt = 'test'
    const job = await service.submit(project, generator.id)
    await vi.waitFor(() => expect(store.generationJobs()[0].stage).toBe('等待生成引擎执行'))
    expect(store.generationJobs()[0].state).toBe('running')
    await service.cancel(job.id)
    await vi.waitFor(() => expect(store.generationJobs()[0].state).toBe('failed'))
    expect(store.generationJobs()[0].error).toContain('清理')
    expect(diagnostics).toHaveBeenCalledWith('error', 'H3 本地生成失败', expect.objectContaining({ jobId: job.id }))
    await service.close()
  })

  it('installs the bundled workflow package without copying a ComfyUI engine or model weights', async () => {
    const { root } = setup(), generationRoot = join(root, 'generation')
    const backend = new ComfyUIGenerationBackend(generationRoot, () => {}, join(process.cwd(), 'resources', 'generation-packages'))
    const status = await backend.status()
    expect(status).toMatchObject({ status: 'missing', packages: [{ id: 'minimax-h3-native', version: '1.0.7', variants: ['fl2va', 'ref2va'] }] })
    expect(existsSync(join(generationRoot, 'packages', 'minimax-h3-native', 'workflows', 'fl2va.json'))).toBe(true)
    expect(existsSync(join(generationRoot, 'engines', 'comfyui-0.34.0-win-cu130'))).toBe(false)
    await backend.close()
  })

  it('activates a compatible ComfyUI engine and model pack without changing project data', async () => {
    const { root } = setup(), generationRoot = join(root, 'generation'), engineRoot = join(generationRoot, 'engines', 'comfy-test'), packageRoot = join(generationRoot, 'packages', 'h3-pack-test')
    mkdirSync(join(engineRoot, 'python_embeded'), { recursive: true }); mkdirSync(join(engineRoot, 'ComfyUI'), { recursive: true }); mkdirSync(join(packageRoot, 'workflows'), { recursive: true })
    writeFileSync(join(engineRoot, 'python_embeded', 'python.exe'), 'fixture'); writeFileSync(join(engineRoot, 'ComfyUI', 'main.py'), 'fixture')
    writeFileSync(join(engineRoot, 'engine.json'), JSON.stringify({ schemaVersion: 1, id: 'comfy-test', name: 'Comfy Test', version: '1.0.0', kind: 'comfyui', python: 'python_embeded/python.exe', main: 'ComfyUI/main.py' }))
    writeFileSync(join(packageRoot, 'workflows', 'fl2va.json'), '{}')
    writeFileSync(join(packageRoot, 'package.json'), JSON.stringify({ schemaVersion: 1, id: 'h3-pack-test', name: 'H3 Pack Test', version: '1.0.0', model: 'MiniMax-H3', compatibleEngineIds: ['comfy-test'], workflows: { fl2va: { template: 'workflows/fl2va.json' } } }))
    const backend = new ComfyUIGenerationBackend(generationRoot)
    // This package-selection fixture must not depend on a real local server on 8189.
    const network = vi.spyOn(globalThis, 'fetch').mockRejectedValue(new TypeError('fixture: server offline'))
    try {
      await expect(backend.activate('h3-pack-test')).resolves.toMatchObject({ status: 'stopped', activePackageId: 'h3-pack-test', packages: [{ id: 'h3-pack-test', active: true }] })
      expect(JSON.parse(readFileSync(join(generationRoot, 'active.json'), 'utf8'))).toMatchObject({ engineId: 'comfy-test', packageId: 'h3-pack-test', port: 8189 })
      network.mockResolvedValue(new Response('{}', { status: 200 }))
      await expect(backend.status()).resolves.toMatchObject({ status: 'error', label: '检测到非托管 ComfyUI' })
    } finally { network.mockRestore(); await backend.close() }
  })

  it('downloads H3 model profiles with resume, SHA-256 verification and shared files', async () => {
    const { root } = setup(), shared = Buffer.from('shared encoder'), fl2va = Buffer.from('fl2va model'), ref2va = Buffer.from('ref2va model')
    const payloads = new Map([['https://modelscope.test/shared', shared], ['https://modelscope.test/fl2va', fl2va], ['https://modelscope.test/ref2va', ref2va]])
    const calls: { url: string; range?: string }[] = []
    const fetcher = async (input: string | URL | Request, init?: RequestInit) => {
      const url = String(input), payload = payloads.get(url)
      if (!payload) return new Response('', { status: 404 })
      const range = new Headers(init?.headers).get('range') || undefined, offset = range ? Number(range.match(/^bytes=(\d+)-$/)?.[1]) : 0
      calls.push({ url, range })
      return new Response(payload.subarray(offset), { status: offset ? 206 : 200, headers: { 'Content-Length': String(payload.length - offset) } })
    }
    const artifact = (id: string, path: string, payload: Buffer) => ({ id, path, bytes: payload.length, sha256: createHash('sha256').update(payload).digest('hex'), urls: [`https://modelscope.test/${id}`] })
    const catalog = { schemaVersion: 1, repository: 'fixture', license: 'fixture', artifacts: [artifact('shared', 'text_encoders/shared.bin', shared), artifact('fl2va', 'diffusion_models/fl2va.bin', fl2va), artifact('ref2va', 'diffusion_models/ref2va.bin', ref2va)], profiles: [{ id: 'fl2va', name: 'FL2VA', variant: 'fl2va', artifactIds: ['shared', 'fl2va'] }, { id: 'ref2va', name: 'Ref2VA', variant: 'ref2va', artifactIds: ['shared', 'ref2va'] }] }
    const repository = new H3ModelRepository(join(root, 'generation'), catalog, fetcher as typeof fetch)
    expect(await repository.licenseAccepted()).toBe(false)
    await repository.acceptLicense()
    expect(await repository.licenseAccepted()).toBe(true)
    mkdirSync(join(repository.modelsRoot, 'text_encoders'), { recursive: true }); writeFileSync(`${join(repository.modelsRoot, 'text_encoders', 'shared.bin')}.partial`, shared.subarray(0, 4))
    await repository.install('fl2va')
    expect(calls.find(call => call.url.endsWith('/shared'))?.range).toBe('bytes=4-')
    expect(await repository.status('fl2va')).toMatchObject({ ready: true, installedBytes: shared.length + fl2va.length })
    calls.length = 0
    await repository.install('ref2va')
    expect(calls.map(call => call.url)).toEqual(['https://modelscope.test/ref2va'])
    expect(readFileSync(join(repository.modelsRoot, 'text_encoders', 'shared.bin'))).toEqual(shared)
    expect(await repository.verify('ref2va')).toBe(true)
  })
})
