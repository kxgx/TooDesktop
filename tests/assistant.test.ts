import { describe, it, expect } from 'vitest'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { consumeChat } from '../packages/ai/chat.ts'
import { AgentService } from '../packages/agent/service.ts'
import { AgentStore } from '../packages/agent/store.ts'
import { commandSchema, defaultSettings, type Snapshot } from '../packages/contracts/index.ts'
import type { AIChatRequest, AIChatResult, AssistantSession, AssistantView, AssistantTask } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'

const until = async (condition: () => boolean, limit = 20000) => { const start = Date.now(); while (!condition()) { if (Date.now() - start > limit) throw new Error('test timeout'); await new Promise(resolve => setTimeout(resolve, 20)) } }
const answer = (text: string, calls: AIChatResult['calls'] = []): AIChatResult => ({ text, calls, inputTokens: 100, outputTokens: 20 })
describe('local assistant', () => {
  it('handles split UTF-8 NDJSON, rejects broken EOF and preserves explicit length completion', async () => {
    const bytes = new TextEncoder().encode(JSON.stringify({ message: { content: '你好' } }) + '\n' + JSON.stringify({ done: true, done_reason: 'stop', eval_count: 2 }))
    const stream = new ReadableStream<Uint8Array>({ start(controller) { for (let i = 0; i < bytes.length; i += 2) controller.enqueue(bytes.slice(i, i + 2)); controller.close() } })
    let text = ''; expect((await consumeChat(stream, delta => { text += delta }, new AbortController().signal)).text).toBe('你好'); expect(text).toBe('你好')
    const incomplete = new Blob(['{"message":{"content":"partial"}}\n']).stream()
    await expect(consumeChat(incomplete, () => {}, new AbortController().signal)).rejects.toThrow('未完成')
    await expect(consumeChat(new Blob(['{"done":true,"done_reason":"length"}']).stream(), () => {}, new AbortController().signal)).resolves.toMatchObject({stopReason:'length',calls:[]})
  })
  it('rejects arbitrary tools, paths and inference endpoints in renderer commands', () => {
    const command = { type: 'assistant.submit', sessionId: randomUUID(), requestId: randomUUID(), text: 'hello', tools: ['desktop_status'], desktopReference: false }
    expect(commandSchema.safeParse(command).success).toBe(true)
    expect(commandSchema.safeParse({ ...command, tools: ['bash', 'powershell', 'read'] }).success).toBe(true)
    for (const patch of [{ tools: ['unknown_tool'] }, { endpoint: 'https://cloud.invalid' }, { file: 'C:/private.txt' }, { text: ' ' }, { sessionId: '../../private' }]) expect(commandSchema.safeParse({ ...command, ...patch }).success).toBe(false)
  })
  it('marks interrupted operations unknown and preserves receipts without replay on restart', () => {
    const root = mkdtempSync(join(tmpdir(), 'too-agent-store-'))
    try {
      let store = new AgentStore(root); const session = store.create(), taskId = randomUUID(), now = new Date().toISOString()
      store.createTask({ id: taskId, sessionId: session.id, phase: 'executing-tool', stage: '更换壁纸', createdAt: now, updatedAt: now }, randomUUID())
      store.createStep({ id: 'call-1', sessionId: session.id, taskId, state: 'running', label: '更换壁纸', tool: 'wallpaper_apply' }, '{}'); store.close()
      store = new AgentStore(root); expect(store.tasks()[0].phase).toBe('interrupted'); expect(store.steps(session.id)[0].state).toBe('unknown'); store.close()
    } finally { rmSync(root, { recursive: true, force: true }) }
  })
  it('executes card actions once, validates their source, preserves snapshots, and imports receipts into Pi context once', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-agent-cards-')), assetId = randomUUID()
    const snapshot = { settings: structuredClone(defaultSettings), displays: [{ id: 'screen', name: '主屏', index: 1, primary: true, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }], assets: [{ id: assetId, name: '保存时的壁纸', kind: 'image', width: 1920, height: 1080 }], generationJobs: [], generationProjects: [], wallpaperStatus: '已应用' } as unknown as Snapshot
    const requests: AIChatRequest[] = [], commands: unknown[] = []
    let release: (() => void) | undefined, hold = true
    const ai = { chat: async (request: AIChatRequest) => { requests.push(request); return answer('收到。') } } as unknown as LocalAIService
    const paths = { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }
    const service = new AgentService(root, paths, ai, { snapshot: () => snapshot, request: async command => {
      commands.push(command)
      if (hold) await new Promise<void>(resolve => { release = resolve })
      if (command.type === 'wallpaper.apply') { snapshot.settings.wallpaperLayout = 'per-display'; snapshot.settings.wallpaperAssignments = [{ displayId: command.displayId!, assetId: command.assetId }]; snapshot.settings.wallpaperFit = command.fit! }
      return { ok: true }
    } }, () => {}, () => {})
    try {
      const session = await service.command({ type: 'assistant.create' }) as AssistantSession, other = await service.command({ type: 'assistant.create' }) as AssistantSession
      const sourceId = `${session.id}:search`
      service.store.createStep({ id: sourceId, sessionId: session.id, taskId: randomUUID(), tool: 'assets_search', label: '查找素材', state: 'completed', result: { text: '素材结果', version: 1, payload: { kind: 'assets', query: '', total: 1, assets: [{ ...snapshot.assets[0] }] } } }, '{}')
      const action = { type: 'assistant.act' as const, sessionId: session.id, requestId: randomUUID(), sourceStepId: sourceId, action: { kind: 'wallpaper' as const, assetId, displayId: 'screen', scope: 'display' as const, fit: 'contain' as const } }
      expect(commandSchema.safeParse(action).success).toBe(true)
      expect(commandSchema.safeParse({ ...action, action: { ...action.action, path: 'C:/private' } }).success).toBe(false)
      await expect(service.command({ ...action, sessionId: other.id })).rejects.toThrow('来源')
      await expect(service.command({ ...action, action: { ...action.action, assetId: randomUUID() } })).rejects.toThrow('不在')
      const task = await service.command(action) as AssistantTask
      await until(() => !!release)
      expect((await service.command(action) as AssistantTask).id).toBe(task.id)
      await expect(service.command({ ...action, action: { ...action.action, fit: 'cover' } })).rejects.toThrow('不同操作')
      await expect(service.command({ ...action, requestId: randomUUID() })).rejects.toThrow('等待')
      expect(commands).toHaveLength(1); expect(requests).toHaveLength(0)
      release!(); hold = false
      await until(() => service.store.taskForRequest(action.requestId)?.phase === 'completed')
      const receipt = service.store.steps(session.id).find(step => step.origin === 'user')!
      expect(receipt.result?.payload).toMatchObject({ kind: 'wallpaper', asset: { name: '保存时的壁纸' }, displays: [{ name: '主屏' }], fit: 'contain' })
      snapshot.assets[0].name = '后来重命名'; snapshot.displays[0].name = '后来改名'
      expect(service.store.step(receipt.id)?.step.result?.payload).toMatchObject({ asset: { name: '保存时的壁纸' }, displays: [{ name: '主屏' }] })
      const submit = { type: 'assistant.submit' as const, sessionId: session.id, requestId: randomUUID(), text: '我刚才做了什么？', tools: ['desktop_status' as const], desktopReference: false }
      await service.command(submit)
      await until(() => service.store.taskForRequest(submit.requestId)?.phase === 'completed')
      expect(JSON.stringify(requests[0].messages)).toContain('保存时的壁纸')
      expect(JSON.stringify(requests[0].messages).match(/用户在 TooDesktop 界面直接操作的回执/g)).toHaveLength(1)
      await service.client.close()
      const next = { ...submit, requestId: randomUUID(), text: '继续' }; await service.command(next)
      await until(() => service.store.taskForRequest(next.requestId)?.phase === 'completed')
      expect(JSON.stringify(requests.at(-1)!.messages).match(/用户在 TooDesktop 界面直接操作的回执/g)).toHaveLength(1)
      const disconnected = snapshot.displays.splice(0)
      const missingScreen = { ...action, requestId: randomUUID() }; await service.command(missingScreen)
      await until(() => service.store.taskForRequest(missingScreen.requestId)?.phase === 'failed')
      snapshot.displays.push(...disconnected); snapshot.assets.splice(0)
      const removed = { ...action, requestId: randomUUID() }; await service.command(removed)
      await until(() => service.store.taskForRequest(removed.requestId)?.phase === 'failed')
      expect(commands).toHaveLength(1)
      expect(service.store.step(receipt.id)?.step.result?.payload).toMatchObject({ asset: { name: '保存时的壁纸' } })
    } finally { release?.(); await service.close(); rmSync(root, { recursive: true, force: true }) }
  }, 60000)
  it('runs the real Pi SDK in Node through three tools, persists history, and cancels a resource wait', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-agent-sdk-')), assetId = randomUUID()
    const snapshot = { settings: structuredClone(defaultSettings), displays: [{ id: 'monitor-1', name: '主显示器', primary: true, index: 1, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }], assets: [{ id: assetId, name: '测试壁纸.png', kind: 'image', width: 1920, height: 1080 }], generationJobs: [], wallpaperStatus: '尚未应用' } as unknown as Snapshot
    const requests: AIChatRequest[] = [], commands: unknown[] = [], resources = new InferenceResources()
    let waiting = false, release!: () => void, longResponse = false, compactions = 0
    const ai = { chat: async (request: AIChatRequest, signal: AbortSignal, delta: (text: string) => void, progress: (stage: string, waiting: boolean) => void) => {
      requests.push(request); progress('等待资源', true)
      return resources.run('qwen', signal, async () => {
        progress('本地处理', false)
        if (waiting) throw new Error('Cancelled wait should not enter inference')
        if (!request.tools.length) { compactions++; delta('用户已更换壁纸。'); return answer('用户已更换壁纸。') }
        const index = requests.length
        const call = index === 1 ? { name: 'desktop_status', arguments: {} } : index === 2 ? { name: 'assets_search', arguments: { query: '测试' } } : index === 3 ? { name: 'wallpaper_apply', arguments: { assetId, displayId: 'monitor-1', scope: 'display', fit: 'cover' } } : undefined
        if (call) return answer('', [{ id: randomUUID(), ...call }])
        const text = longResponse ? '已完成。'.repeat(22000) : '已经完成。'; delta(text); return answer(text)
      })
    } } as unknown as LocalAIService
    const service = new AgentService(root, { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }, ai, { snapshot: () => snapshot, request: async command => { commands.push(command); if (command.type === 'wallpaper.apply') { snapshot.settings.wallpaperLayout = 'per-display'; snapshot.settings.wallpaperAssignments = [{ displayId: 'monitor-1', assetId: command.assetId }]; snapshot.wallpaperStatus = '壁纸已启用' }; return { ok: true } } }, () => {}, () => {})
    try {
      const session = await service.command({ type: 'assistant.create' }) as AssistantSession
      const requestId = randomUUID()
      const command = { type: 'assistant.submit' as const, sessionId: session.id, requestId, text: '把测试壁纸应用到主显示器', tools: ['desktop_status', 'assets_search', 'wallpaper_apply'] as const, desktopReference: true }
      await service.command({ ...command, tools: [...command.tools] })
      await until(() => ['completed', 'failed'].includes(service.overview().tasks[0]?.phase))
      expect(service.overview().tasks[0].error).toBeUndefined()
      expect(commands).toHaveLength(1); expect(requests).toHaveLength(4)
      expect(requests[3].messages.filter(message => message.role === 'tool')).toHaveLength(3)
      expect(requests.every(request => request.tools.every(tool => ['desktop_status', 'assets_search', 'wallpaper_apply'].includes(tool.name)))).toBe(true)
      const view = await service.command({ type: 'assistant.open', sessionId: session.id }) as AssistantView
      expect(view.steps).toHaveLength(3); expect(view.messages.at(-1)?.text).toContain('已经完成')
      expect(view.messages[0].text).toBe(command.text) // no hidden reference payload in the UI
      await service.command({ ...command, tools: [...command.tools] }); expect(commands).toHaveLength(1)
      longResponse = true
      await service.command({ ...command, requestId: randomUUID(), text: '请继续说明', tools: ['desktop_status'] })
      await until(() => ['completed', 'failed'].includes(service.overview().tasks[0]?.phase)); longResponse = false
      await service.command({ ...command, requestId: randomUUID(), text: '继续', tools: ['desktop_status'] })
      await until(() => ['completed', 'failed'].includes(service.overview().tasks[0]?.phase))
      expect(service.overview().tasks[0].error).toBeUndefined(); expect(compactions).toBeGreaterThan(0)
      const occupied = resources.run('h3', new AbortController().signal, () => new Promise<void>(resolve => { release = resolve }))
      await until(() => !!release); waiting = true
      await service.command({ ...command, requestId: randomUUID(), text: '再查一下', tools: ['desktop_status'] })
      await until(() => service.overview().tasks[0]?.phase === 'waiting-resource')
      await service.command({ type: 'assistant.cancel', taskId: service.overview().tasks[0].id })
      expect(service.overview().tasks[0].phase).toBe('cancelled'); expect(commands).toHaveLength(1)
      release(); await occupied
      await service.client.close()
      const reopened = await service.command({ type: 'assistant.open', sessionId: session.id }) as AssistantView
      expect(reopened.messages.some(message => message.text === '已经完成。')).toBe(true)
    } finally { release?.(); await service.close(); rmSync(root, { recursive: true, force: true }) }
  }, 60000)
})
