import { afterEach, expect, it, vi } from 'vitest'
import { mkdtempSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { ModelRouter, modelChoice } from '../packages/ai/model-router.ts'
import { FlashNextService } from '../packages/ai/flash-next-service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { flashNextArgs } from '../packages/integrations/flash-next-runtime.ts'
import { managedModel, flashNextModel, qwenIq4Model } from '../packages/contracts/models.ts'
import { qwenIq4Args, qwenIq4Deployment } from '../packages/ai/qwen-iq4.ts'
import { compactionBudget } from '../packages/contracts/model-budget.ts'
import config from '../config/models.json'
import type { AIChatRequest } from '../packages/contracts/assistant.ts'
const roots: string[] = []
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); for (const path of roots.splice(0)) rmSync(path, { recursive: true, force: true }) })
function paths() { const root = mkdtempSync(join(tmpdir(), 'too-flash-')); roots.push(root); return { data: root, models: join(root, 'models'), runtime: join(root, 'runtime'), logs: join(root, 'logs') } }
const request: AIChatRequest = { messages: [{ role: 'user', content: 'Reply OK' }], tools: [], maxTokens: 128 }
const codec = { encrypt: (s: string) => s, decrypt: (s: string) => s }
it('routes both managed choices distinctly and preserves the original default and frozen revision', async () => {
  const local = { chat: vi.fn(async (..._args: unknown[]) => ({ text: 'OK', calls: [], inputTokens: 1, outputTokens: 1 })) }
  const router = new ModelRouter(paths().data, local, new InferenceResources(), codec)
  expect(router.resolve().id).toBe(managedModel.id)
  expect(router.list().map(p => p.id)).toEqual([managedModel.id, flashNextModel.id, qwenIq4Model.id])
  await router.chat(request, modelChoice(flashNextModel), new AbortController().signal, () => {}, () => {})
  expect(local.chat.mock.calls[0][4]).toBe(flashNextModel.id)
  expect(() => router.resolve(flashNextModel.id, 2)).toThrow('配置已改变')
  expect(() => router.remove(flashNextModel.id)).toThrow('不能删除')
  expect(flashNextModel.contextWindow).toBe(config.flashNext.contextLength)
  expect(flashNextModel.maxTokens).toBe(config.flashNext.maxOutputTokens)
  await router.chat(request, modelChoice(qwenIq4Model), new AbortController().signal, () => {}, () => {})
  expect(local.chat.mock.calls[1][4]).toBe(qwenIq4Model.id)
  expect(() => router.resolve(qwenIq4Model.id, 2)).toThrow('配置已改变')
  expect(() => router.remove(qwenIq4Model.id)).toThrow('不能删除')
})
it('launch parameters keep owned offline inference and CPU/GPU placement without cloud or context fallback', () => {
  const p = paths(), args = flashNextArgs(p, 'test-key')
  expect(args[args.indexOf('--host') + 1]).toBe('127.0.0.1')
  expect(args).toContain('--offline'); expect(args).toContain('--no-webui')
  expect(args[args.indexOf('--ctx-size') + 1]).toBe(String(config.flashNext.contextLength))
  expect(args[args.indexOf('--override-tensor') + 1]).toBe('per_layer_token_embd=CPU')
  expect(args).not.toContain('-hf')
  expect(args[args.indexOf('--model') + 1]).toContain(p.models)
})
it('IQ4 retains 128K and Pi compaction with a GPU-only layer placement', () => {
  const args = qwenIq4Args(paths(), 'test-key')
  expect(args[args.indexOf('--ctx-size') + 1]).toBe('131072')
  expect(args[args.indexOf('--gpu-layers') + 1]).toBe('all')
  expect(args).not.toContain('--n-cpu-moe'); expect(args).not.toContain('--override-tensor')
  expect(qwenIq4Model.contextWindow).toBe(config.qwenIq4.contextLength)
  expect(compactionBudget(qwenIq4Model.contextWindow, qwenIq4Model.maxTokens)).toEqual({ enabled: true, reserveTokens: 36864, keepRecentTokens: 20000 })
})
it.each([undefined, qwenIq4Deployment])('hands off owned resources before loading, returns streamed output and unloads before H3 (%j)', async deployment => {
  const resources = new InferenceResources(), order: string[] = [], p = paths()
  resources.register('qwen', async () => { order.push('stop-qwen') })
  await resources.run('qwen', new AbortController().signal, async () => {})
  const model = deployment?.model || flashNextModel
  const service = new FlashNextService(p, resources, () => {}, () => {}, {}, deployment)
  vi.spyOn(service.installation, 'ensure').mockResolvedValue(undefined)
  vi.spyOn(service.runtime, 'start').mockImplementation(async () => { order.push('start-flash') })
  vi.spyOn(service.runtime, 'stop').mockImplementation(async () => { order.push('stop-flash') })
  const fetch = vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body)); expect(body.model).toBe(model.model); expect(body.max_tokens).toBe(128)
    expect(body.stream_options).toEqual({ include_usage: true })
    expect((init?.headers as Record<string, string>).Authorization).toBe('Bearer ' + service.runtime.key)
    return new Response('data: {"choices":[{"index":0,"delta":{"content":"OK"},"finish_reason":"stop"}]}\n\ndata: {"choices":[],"usage":{"prompt_tokens":8,"completion_tokens":1}}\n\ndata: [DONE]\n\n')
  }); vi.stubGlobal('fetch', fetch)
  try {
    const result = await service.chat(request, new AbortController().signal, () => {}, () => {})
    expect(result.text).toBe('OK'); expect(result.inputTokens).toBe(8); expect(service.snapshot().state).toBe('ready')
    await resources.run('h3', new AbortController().signal, async () => { order.push('start-h3') })
    expect(order).toEqual(['stop-qwen', 'start-flash', 'stop-flash', 'start-h3'])
  } finally { await service.close() }
})
it('cancellation drains the live Flash runtime before another request can acquire resources', async () => {
  const resources = new InferenceResources(), service = new FlashNextService(paths(), resources, () => {}, () => {}), controller = new AbortController()
  let started = false, stopped = false, release!: () => void
  vi.spyOn(service.installation, 'ensure').mockResolvedValue(undefined)
  vi.spyOn(service.runtime, 'start').mockResolvedValue(undefined)
  vi.spyOn(service.runtime, 'stop').mockImplementation(async () => { if (!stopped) await new Promise<void>(resolve => { release = () => { stopped = true; resolve() } }) })
  vi.stubGlobal('fetch', vi.fn((_url: unknown, init?: RequestInit) => new Promise((_resolve, reject) => { started = true; init!.signal!.addEventListener('abort', () => reject(Error('cancelled')), { once: true }) })))
  const running = service.chat(request, controller.signal, () => {}, () => {}).catch(e => e)
  try {
    await vi.waitFor(() => expect(started).toBe(true)); controller.abort()
    let next = false; const queued = resources.run('qwen', new AbortController().signal, async () => { next = true })
    await vi.waitFor(() => expect(release).toBeDefined()); expect(next).toBe(false)
    release(); await running; await queued; expect(next).toBe(true)
  } finally { release?.(); await service.close() }
})
