import { mkdirSync, writeFileSync, readFileSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentService } from '../packages/agent/service.ts'
import { LocalAIService } from '../packages/ai/service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { defaultSettings } from '../packages/contracts/index.ts'

const root = resolve(import.meta.dirname, '..'), evidence = join(root, '.data', `assistant-model-${Date.now()}`)
mkdirSync(evidence, { recursive: true })
const live = process.argv.includes('--live-desktop')
const assetId = randomUUID(), fixtures = { settings: structuredClone(defaultSettings), displays: [{ id: 'test-primary', name: '测试主屏', primary: true, index: 1, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }], assets: [{ id: assetId, name: '蓝色海岸.png', kind: 'image', width: 1920, height: 1080 }], generationJobs: [], wallpaperStatus: '测试后端' }
let liveApi, liveOriginal
const callLive = async command => {
  const response = await fetch(liveApi.endpoint, { method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${liveApi.token}` }, body: JSON.stringify({ v: 1, requestId: randomUUID(), command }), signal: AbortSignal.timeout(40000) })
  const reply = await response.json(); if (!reply.ok) throw new Error(reply.error || '桌面测试接口失败'); return reply.data
}
if (live) {
  liveApi = JSON.parse(readFileSync(join(root, '.data/app/local-api.json'), 'utf8'))
  liveOriginal = await callLive({ type: 'snapshot' })
  if (!liveOriginal.settings.wallpaperId || liveOriginal.settings.wallpaperLayout === 'per-display' || liveOriginal.event.phase === 'running') throw new Error('当前桌面不适合安全重应用测试')
  Object.assign(fixtures, liveOriginal)
}
const resources = new InferenceResources(), runtime = new LocalModelRuntime(root)
const records = [], calls = [], started = Date.now()
const ai = new LocalAIService(join(evidence, 'ai'), runtime, resources, () => {}, (level, message) => records.push({ level, message }))
const service = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, {
  snapshot: () => fixtures,
  request: async command => {
    calls.push(command.type)
    if (command.type !== 'wallpaper.apply') throw new Error('测试不允许此操作')
    if (live) {
      const selectedDisplay = liveOriginal.displays.find(display => display.id === liveOriginal.settings.wallpaperDisplayId) || liveOriginal.displays.find(display => display.primary)
      assert.equal(command.assetId, liveOriginal.settings.wallpaperId)
      assert.equal(command.displayId, selectedDisplay.id)
      assert.equal(command.fit, liveOriginal.settings.wallpaperFit)
      assert.equal(command.scope, liveOriginal.settings.wallpaperLayout === 'single' ? 'display' : liveOriginal.settings.wallpaperLayout)
      // The existing application's public API may be an older build. Reapply exactly its current plan.
      await callLive({ type: 'wallpaper.apply', assetId: command.assetId, displayId: command.displayId })
      const after = await callLive({ type: 'snapshot' }); assert.deepEqual(after.settings, liveOriginal.settings)
      fixtures.wallpaperStatus = after.wallpaperStatus
      // Agent receipt uses a normalized target view; the actual persisted plan above remains unchanged.
      if (command.scope === 'display') fixtures.settings = { ...after.settings, wallpaperLayout: 'per-display', wallpaperAssignments: [{ displayId: command.displayId, assetId: command.assetId }] }
    } else { fixtures.settings.wallpaperLayout = command.scope === 'display' ? 'per-display' : command.scope; fixtures.settings.wallpaperFit = command.fit; fixtures.settings.wallpaperId = command.assetId; fixtures.settings.wallpaperAssignments = [{ displayId: command.displayId, assetId: command.assetId }] }
    return { ok: true }
  }
}, update => { const task = update.overview.tasks[0]; if (task && records.at(-1)?.stage !== task.stage) { records.push({ phase: task.phase, stage: task.stage }); console.log(`${task.phase}: ${task.stage}`) } }, (level, message, details) => records.push({ level, message, details }))
try {
  const session = await service.command({ type: 'assistant.create' })
  const text = live ? '请先查询当前桌面状态，再通过素材搜索找到当前正在使用的壁纸。把它原样重新应用到当前屏幕和当前作用范围，保持画面适配不变；不要选用别的素材。完成后再查一次桌面状态，告诉我结果。' : '请先查询显示器，再找名为蓝色海岸的图片，把它用裁剪铺满的方式应用到测试主屏，最后查询桌面状态确认结果。'
  await service.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text, tools: ['desktop_status', 'assets_search', 'wallpaper_apply'], desktopReference: false })
  while (!['completed', 'failed', 'cancelled'].includes(service.overview().tasks[0]?.phase)) {
    if (Date.now() - started > 600000) { await service.command({ type: 'assistant.cancel', taskId: service.overview().tasks[0].id }); throw new Error('真实模型验证超过十分钟') }
    await new Promise(resolve => setTimeout(resolve, 500))
  }
  const task = service.overview().tasks[0], view = await service.command({ type: 'assistant.open', sessionId: session.id })
  assert.equal(task.phase, 'completed', task.error)
  assert.equal(calls.length, 1, '模型必须实际调用应用工具一次')
  const tools = view.steps.map(step => step.tool)
  assert.ok(tools.includes('desktop_status') && tools.includes('assets_search') && tools.includes('wallpaper_apply'))
  assert.ok(view.messages.at(-1)?.text)
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ liveDesktop: live, actualModel: true, durationMs: Date.now() - started, tools, taskState: task.phase, records }, null, 2))
  console.log(`真实本地模型验证通过；桌面后端=${live ? '真实引擎，原样重应用并确认设置未变' : '测试夹具'}；证据 ${evidence}`)
} finally { await service.close(); await ai.close() }
