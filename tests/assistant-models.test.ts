import { it, expect, vi } from 'vitest'
import { mkdtempSync, rmSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import { ModelRouter, modelChoice, requestCost } from '../packages/ai/model-router.ts'
import { endpointUrl } from '../packages/ai/model-endpoint.ts'
import { consumeCompletions } from '../packages/ai/remote-chat.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { managedModel, type ModelProfileInput } from '../packages/contracts/models.ts'
import { AgentService } from '../packages/agent/service.ts'
import type { AIChatRequest, AIChatResult, AssistantSession, AssistantTask, AssistantFile, AssistantView } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import { defaultSettings, type Snapshot } from '../packages/contracts/index.ts'

const result: AIChatResult = { text: 'received', calls: [], inputTokens: 2, outputTokens: 2 }
const request: AIChatRequest = { messages: [{ role: 'user', content: 'describe', images: [{ mimeType: 'image/jpeg', data: Buffer.from('pixels').toString('base64') }] }], tools: [], maxTokens: 512 }
const profile: ModelProfileInput = { name: 'Custom', protocol: 'openai-compatible', location: 'remote', baseUrl: 'https://example.invalid/v1', model: 'vision-model', vision: true, tools: true, contextWindow: 32768, maxTokens: 512 }
// Test codec only; production uses Electron safeStorage / Windows DPAPI.
const codec = { encrypt: (v: string) => Buffer.from(v).toString('base64'), decrypt: (v: string) => Buffer.from(v, 'base64').toString() }
const event = (value: unknown) => 'data: ' + (typeof value === 'string' ? value : JSON.stringify(value)) + '\r\n\r\n'
const stream = (text: string) => new ReadableStream<Uint8Array>({ start(controller) { const bytes = new TextEncoder().encode(text); for (let n = 0; n < bytes.length; n += 7) controller.enqueue(bytes.slice(n, n + 7)); controller.close() } })
const finished = event({ choices: [{ index: 0, delta: {}, finish_reason: 'stop' }] }) + event('[DONE]')
const until = async (test: () => boolean) => { await vi.waitFor(() => expect(test()).toBe(true), { timeout: 20000, interval: 25 }) }
async function http(handler: (req: IncomingMessage, res: ServerResponse, body: any) => void) {
  const server = createServer((req, res) => { let body = ''; req.on('data', bytes => { body += bytes }); req.on('end', () => handler(req, res, body ? JSON.parse(body) : undefined)) })
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve))
  return { url: 'http://127.0.0.1:' + (server.address() as { port: number }).port, close: async () => { server.closeAllConnections(); await new Promise<void>(resolve => server.close(() => resolve())) } }
}

it('joins provider paths, prevents mislabeled remote endpoints, keeps encrypted credentials out of choices, and invalidates stale revisions', () => {
  const root = mkdtempSync(join(tmpdir(), 'too-model-config-'))
  try {
    const router = new ModelRouter(root, { chat: vi.fn() }, new InferenceResources(), codec)
    expect(() => endpointUrl({ ...profile, location: 'local' }, 'models')).toThrow('环回')
    expect(() => endpointUrl({ ...profile, baseUrl: 'http://example.invalid' }, 'models')).toThrow('HTTPS')
    expect(() => endpointUrl({ ...profile, baseUrl: 'https://user:secret@example.invalid' }, 'models')).toThrow('密钥')
    expect(endpointUrl(profile, 'chat/completions').pathname).toBe('/v1/chat/completions')
    const saved = router.save(profile, 'test-secret-not-for-logs')
    expect(JSON.stringify(router.list())).not.toContain('test-secret'); expect(JSON.stringify(modelChoice(saved))).not.toContain('baseUrl')
    expect(readFileSync(join(root, 'models.json'), 'utf8')).not.toContain('test-secret-not-for-logs')
    const reopened = new ModelRouter(root, { chat: vi.fn() }, new InferenceResources(), codec)
    expect(reopened.resolve(saved.id).hasKey).toBe(true)
    reopened.save({ ...profile, id: saved.id, revision: saved.revision, model: 'new-model' }, '')
    expect(() => reopened.resolve(saved.id, saved.revision)).toThrow('已改变'); expect(reopened.resolve(saved.id).hasKey).toBe(false)
    expect(requestCost({ ...request, messages: [{ ...request.messages[0], images: [{ mimeType: 'image/jpeg', data: 'a'.repeat(800000) }] }] })).toBeLessThan(4000)
  } finally { rmSync(root, { recursive: true, force: true }) }
})

it('decodes split UTF-8 SSE and parallel tool argument fragments; rejects broken transport and preserves incomplete output without tool calls', async () => {
  const chunks = event({ choices: [{ index: 0, delta: { content: '你好', tool_calls: [{ index: 0, id: 'call_a', function: { name: 'file_read', arguments: '{"fileId":' } }, { index: 1, id: 'call_b', function: { name: 'desktop_status', arguments: '{}' } }] } }] })
    + event({ choices: [{ index: 0, delta: { tool_calls: [{ index: 0, function: { arguments: '"sample"}' } }] }, finish_reason: 'tool_calls' }] })
    + event({ choices: [], usage: { prompt_tokens: 20, completion_tokens: 8 } }) + event('[DONE]')
  let text = ''; const parsed = await consumeCompletions(stream(chunks), value => { text += value }, new AbortController().signal)
  expect(text).toBe('你好'); expect(parsed.inputTokens).toBe(20); expect(parsed.calls).toEqual([{ id: 'call_a', name: 'file_read', arguments: { fileId: 'sample' } }, { id: 'call_b', name: 'desktop_status', arguments: {} }])
  await expect(consumeCompletions(stream(chunks.replace(event('[DONE]'), '')), () => {}, new AbortController().signal)).rejects.toThrow('提前结束')
  await expect(consumeCompletions(stream(event({ choices: [{ index: 0, delta: {content:'partial',tool_calls:[{index:0,id:'unsafe',function:{name:'write',arguments:'{broken'}}]}, finish_reason: 'length' }] }) + event('[DONE]')), () => {}, new AbortController().signal)).resolves.toMatchObject({stopReason:'length',text:'partial',calls:[]})
})

it('bounds distinct tool calls rather than provider indices and rejects an oversized batch without returning partial calls', async () => {
  const fragment = (index: number) => ({ index, id: 'call_' + index, function: { name: 'browser_open', arguments: '{"url":"http://127.0.0.1:5173"}' } })
  const response = (tool_calls: unknown[]) => event({ choices: [{ index: 0, delta: { tool_calls }, finish_reason: 'tool_calls' }] }) + event('[DONE]')
  const signal = new AbortController().signal
  expect((await consumeCompletions(stream(response([fragment(82)])), () => {}, signal)).calls).toHaveLength(1)
  expect((await consumeCompletions(stream(response(Array.from({ length: 16 }, (_, n) => fragment(n * 2)))), () => {}, signal)).calls).toHaveLength(16)
  await expect(consumeCompletions(stream(response(Array.from({ length: 17 }, (_, n) => fragment(n)))), () => {}, signal)).rejects.toThrow('本批操作尚未执行')
  await expect(consumeCompletions(stream(response([fragment(-1)])), () => {}, signal)).rejects.toThrow()
})

it('routes actual HTTP images and tool IDs to both protocols, redacts server errors, and never falls back to the managed model', async () => {
  const root = mkdtempSync(join(tmpdir(), 'too-model-http-')), calls: { url: string; key?: string; body: any }[] = []
  const server = await http((req, res, body) => {
    calls.push({ url: req.url!, key: req.headers.authorization, body })
    if (req.url === '/v1/models') return void res.end(JSON.stringify({ data: [{ id: profile.model }] }))
    if (body?.model === 'fail') { res.writeHead(401); return void res.end('private-provider-error test-secret') }
    if (req.url === '/api/chat') return void res.end(JSON.stringify({ message: { content: 'ollama' }, done: true, done_reason: 'stop', eval_count: 2 }) + '\n')
    res.writeHead(200, { 'Content-Type': 'text/event-stream' }); res.end(event({ choices: [{ index: 0, delta: { content: 'compatible' } }] }) + finished)
  })
  const local = { chat: vi.fn(async () => result) }, resources = new InferenceResources(), router = new ModelRouter(root, local, resources, codec)
  try {
    const custom = router.save({ ...profile, baseUrl: server.url + '/v1' }, 'test-secret')
    expect((await router.test(custom.id)).detail).toContain('找到')
    const req: AIChatRequest = { ...request, messages: [...request.messages, { role: 'assistant', content: '', toolCalls: [{ id: 'call_a', name: 'desktop_status', arguments: {} }] }, { role: 'tool', content: '{}', toolName: 'desktop_status', toolCallId: 'call_a' }] }
    expect((await router.chat(req, modelChoice(custom), new AbortController().signal, () => {}, () => {})).text).toBe('compatible')
    expect(calls[1].url).toBe('/v1/chat/completions'); expect(calls[1].key).toBe('Bearer test-secret')
    expect(calls[1].body.messages[0].content[1].image_url.url).toContain('data:image/jpeg;base64,')
    expect(calls[1].body.messages[2].tool_call_id).toBe('call_a')
    const ollama = router.save({ ...profile, name: 'Ollama', location: 'local', protocol: 'ollama', baseUrl: server.url })
    await router.chat(request, modelChoice(ollama), new AbortController().signal, () => {}, () => {})
    expect(calls[2].body.messages[0].images).toEqual([request.messages[0].images![0].data])
    const broken = router.save({ ...profile, baseUrl: server.url + '/v1', model: 'fail' })
    await expect(router.chat(request, modelChoice(broken), new AbortController().signal, () => {}, () => {})).rejects.toThrow('HTTP 401')
    expect(local.chat).not.toHaveBeenCalled()
    const textOnly = router.save({ ...profile, vision: false, tools: false })
    await expect(router.chat(request, modelChoice(textOnly), new AbortController().signal, () => {}, () => {})).rejects.toThrow('看图')
    const wrongCodec = new ModelRouter(root, local, resources, { ...codec, decrypt() { throw Error('private') } })
    await expect(wrongCodec.test(custom.id)).rejects.toThrow('重新填写')
  } finally { await server.close(); rmSync(root, { recursive: true, force: true }) }
})

it('cancels an in-flight compatible HTTP stream without local fallback', async () => {
  const root = mkdtempSync(join(tmpdir(), 'too-model-abort-')); let started = false
  const server = await http((_req, res) => { res.writeHead(200, { 'Content-Type': 'text/event-stream' }); res.write(': waiting\n\n'); started = true })
  const local = { chat: vi.fn() }, router = new ModelRouter(root, local, new InferenceResources(), codec), signal = new AbortController()
  try {
    const saved = router.save({ ...profile, baseUrl: server.url })
    const pending = router.chat(request, modelChoice(saved), signal.signal, () => {}, () => {}).catch(error => error)
    await until(() => started); signal.abort()
    expect((await pending).message).toContain('已取消'); expect(local.chat).not.toHaveBeenCalled()
  } finally { await server.close(); rmSync(root, { recursive: true, force: true }) }
})

it('passes image pixels and history through real Pi IPC, freezes queued model choice and prevents edits during a task', async () => {
  const root = mkdtempSync(join(tmpdir(), 'too-model-pi-')); const seen: AIChatRequest[] = []; let unblock!: () => void
  const ai = { chat: async (req: AIChatRequest) => { seen.push(req); if (seen.length === 1) await new Promise<void>(resolve => { unblock = resolve }); return result } } as unknown as LocalAIService
  const router = new ModelRouter(join(root, 'ai'), ai, new InferenceResources(), codec)
  const snapshot = { settings: defaultSettings, displays: [], assets: [], generationJobs: [], wallpaperStatus: '' } as unknown as Snapshot
  const agent = new AgentService(join(root, 'agent'), { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }, ai, { snapshot: () => snapshot, request: async () => { throw Error('No side effects') } }, () => {}, () => {}, { async reveal() {}, async folder() {}, image(bytes) { return { bytes, width: 8, height: 8, thumbnail: 'data:image/jpeg;base64,' + bytes.toString('base64') } } }, router)
  try {
    const session = await agent.command({ type: 'assistant.create' }) as AssistantSession
    const image = await agent.command({ type: 'assistant.import', sessionId: session.id, name: 'fixture.jpg', base64: Buffer.from('normalized-jpeg-fixture').toString('base64') }) as AssistantFile
    const submit = { type: 'assistant.submit' as const, sessionId: session.id, requestId: randomUUID(), text: 'What is in the image?', attachments: [image.id], tools: [], desktopReference: false, modelId: managedModel.id, modelRevision: 1 }
    const task = await agent.command(submit) as AssistantTask
    await until(() => seen.length === 1)
    expect(seen[0].messages.findLast(message => message.role === 'user')?.images?.[0].data).toBe(Buffer.from('normalized-jpeg-fixture').toString('base64'))
    await expect(agent.command({ type: 'assistant.model.save', profile })).rejects.toThrow()
    await agent.command({ ...submit, requestId: randomUUID(), attachments: [], text: 'Remember that image', mode: 'queue' })
    expect(agent.store.queue()[0].command.modelId).toBe(managedModel.id)
    unblock(); await until(() => seen.length === 2 && agent.overview().tasks.every(task => task.phase === 'completed'))
    expect(seen[1].messages.some(message => message.images?.length)).toBe(true)
    expect(agent.store.taskForRequest(submit.requestId)?.model?.id).toBe(managedModel.id)
    const view = await agent.command({ type: 'assistant.open', sessionId: session.id }) as AssistantView
    expect(view.messages.find(message => message.taskId === task.id && message.role === 'user')?.attachments).toEqual([image.id])
    const textOnly = router.save({ ...profile, vision: false })
    await expect(agent.command({ ...submit, requestId: randomUUID(), modelId: textOnly.id, modelRevision: textOnly.revision })).rejects.toThrow('看图')
  } finally { unblock?.(); await agent.close(); rmSync(root, { recursive: true, force: true }) }
}, 60000)
