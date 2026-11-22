import { mkdirSync, readFileSync, writeFileSync, readdirSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { LocalAIService } from '../packages/ai/service.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { ModelRouter, modelChoice } from '../packages/ai/model-router.ts'
import { qwenIq4Model } from '../packages/contracts/models.ts'
import { AgentService } from '../packages/agent/service.ts'
import { AgentClient } from '../packages/agent/client.ts'
import { defaultSettings } from '../packages/contracts/index.ts'

const root = resolve(import.meta.dirname, '..'), evidence = join(root, '.data', 'qwen-iq4-check-' + Date.now())
mkdirSync(evidence, { recursive: true })
const resources = new InferenceResources(), metrics = [], records = []
const ai = new LocalAIService(join(root, '.data/app/ai'), new LocalModelRuntime(root), resources, () => {}, (level, message, details) => { records.push({ level, message, details }); if (message === 'Qwen 27B IQ4 引擎') console.log(details.line) })
const router = new ModelRouter(join(evidence, 'models'), ai, resources, { encrypt() { throw Error('No remote credentials') }, decrypt() { throw Error('No remote credentials') } })
let lastStage = ''
const progress = stage => { if (stage !== lastStage) { lastStage = stage; console.log(stage) } }
async function chat(name, messages, tools = []) {
  const begin = Date.now(); let first
  const result = await router.chat({ messages, tools, maxTokens: 2048 }, modelChoice(qwenIq4Model), AbortSignal.timeout(20 * 60 * 1000), () => { first ??= Date.now() }, progress)
  metrics.push({ name, elapsedMs: Date.now() - begin, firstTextMs: first ? first - begin : undefined, inputTokens: result.inputTokens, outputTokens: result.outputTokens, calls: result.calls.map(c => c.name), text: result.text, stopReason: result.stopReason })
  writeFileSync(join(evidence, 'progress.json'), JSON.stringify({ metrics, records }, null, 2)); return result
}
let agent
try {
  const text = await chat('text', [{ role: 'user', content: '请简短回答：17加25等于多少？' }]); assert.match(text.text, /42/)
  const initial = [{ role: 'user', content: '请调用 read_test_value 工具读取数值，然后告诉我它的两倍。不要猜测工具返回值。' }]
  const tools = [{ name: 'read_test_value', description: '读取测试用的数值', parameters: { type: 'object', properties: {}, additionalProperties: false, required: [] } }]
  const call = await chat('tool-call', initial, tools); assert.equal(call.calls.length, 1); assert.equal(call.calls[0].name, 'read_test_value')
  const final = await chat('tool-result', [...initial, { role: 'assistant', content: call.text, toolCalls: call.calls }, { role: 'tool', toolCallId: call.calls[0].id, toolName: 'read_test_value', content: '{"value":2121}' }], tools)
  assert.match(final.text, /4242/)
  const fixtureDir = readdirSync(join(root, '.data')).filter(name => name.startsWith('assistant-check-') && existsSync(join(root, '.data', name, 'assistant-result.json'))).sort().at(-1)
  assert.ok(fixtureDir, 'Run assistant:check first')
  const image = readFileSync(join(root, '.data', fixtureDir, 'vision-sample.jpg')).toString('base64')
  const vision = await chat('vision', [{ role: 'user', content: '用一句中文描述图中左右两个物体分别是什么颜色和形状。', images: [{ mimeType: 'image/jpeg', data: image }] }])
  assert.match(vision.text, /红/); assert.match(vision.text, /蓝/); assert.match(vision.text, /圆/)
  const fixture = { settings: defaultSettings, displays: [{ id: 'fixture-display', name: '测试屏幕', primary: true, index: 1, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }], assets: [], generationJobs: [], wallpaperStatus: '未设置' }
  agent = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, { snapshot: () => fixture, request: async () => { throw Error('No real desktop mutations in validation') } }, update => { const task = update.overview.tasks[0]; if (task) progress(task.stage) }, () => {}, undefined, router)
  const session = await agent.command({ type: 'assistant.create' })
  const task = await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text: '调用桌面状态工具，告诉我目前有几个显示器。', tools: ['desktop_status'], desktopReference: false, modelId: qwenIq4Model.id, modelRevision: 1 })
  const deadline = Date.now() + 10 * 60 * 1000
  while (!['completed', 'failed', 'cancelled'].includes(agent.overview().tasks.find(t => t.id === task.id)?.phase)) { if (Date.now() > deadline) { await agent.command({ type: 'assistant.cancel', taskId: task.id }); throw Error('Pi validation timed out') }; await new Promise(r => setTimeout(r, 500)) }
  const completed = agent.overview().tasks.find(t => t.id === task.id); assert.equal(completed.phase, 'completed', completed.error); assert.equal(completed.model.id, qwenIq4Model.id)
  const view = await agent.command({ type: 'assistant.open', sessionId: session.id }); assert.ok(view.steps.some(t => t.tool === 'desktop_status' && t.state === 'completed'))
  await agent.close(); agent = undefined
  mkdirSync(join(evidence, 'compact'), { recursive: true })
  const client = new AgentClient(join(evidence, 'compact'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') })
  const compactCalls = [], phases = [], compactController = new AbortController(), compactTimer = setTimeout(() => compactController.abort(), 15 * 60 * 1000)
  client.onMessage = m => {
    if (m.type === 'phase') { phases.push(m.data); console.log('Pi ' + m.data) }
    if (m.type === 'model') void (async () => {
      try {
        const r = await router.chat(m.data, modelChoice(qwenIq4Model), compactController.signal, text => client.send({ id: m.id, type: 'delta', data: text }), progress)
        compactCalls.push({ modelId: qwenIq4Model.id, input: r.inputTokens, output: r.outputTokens, stop: r.stopReason })
        client.send({ id: m.id, type: 'reply', data: r })
      } catch (e) { client.send({ id: m.id, type: 'reply', error: String(e) }) }
    })()
  }
  let compaction
  try {
    const sessionId = randomUUID(), entries = [{ type: 'session', version: 3, id: sessionId, cwd: evidence, timestamp: new Date().toISOString() }]
    const markers = ['maple-5731','quartz-2068','linen-9147','birch-3802']; let parentId = null
    for (let part = 0; part < 4; part++) {
      const content = Array.from({ length: 450 }, (_, n) => 'Record ' + part + '-' + n + ': sector=' + (n % 71) + '; weight=' + ((n * 17) % 997) + '; code=ordinary; status=checked.').join('\n') + '\nMARKER ' + part + ': secret=' + markers[part]
      const id = randomUUID(); entries.push({ type: 'message', id, parentId, timestamp: new Date().toISOString(), message: { role: 'user', content: [{ type: 'text', text: content }], timestamp: Date.now() } }); parentId = id
      const replyId = randomUUID(); entries.push({ type: 'message', id: replyId, parentId, timestamp: new Date().toISOString(), message: { role: 'assistant', content: [{ type: 'text', text: '已记录本段资料。' }], timestamp: Date.now(), api: 'toodesktop-ipc', provider: 'toodesktop-local', model: qwenIq4Model.model, stopReason: 'stop', usage: { input: 10000, output: 10, cacheRead: 0, cacheWrite: 0, totalTokens: 10010, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } } }); parentId = replyId
    }
    await client.request('control', sessionId, { action: 'import', value: entries.map(e => JSON.stringify(e)).join('\n') })
    await client.request('run', sessionId, { text: '/compact', operation: { kind: 'compact', text: '逐字保留所有 MARKER 的编号及其 secret，其余普通 Record 无需保留。' }, tools: [], cwd: evidence, model: modelChoice(qwenIq4Model) }, randomUUID())
    const info = await client.request('control', sessionId, { action: 'info' }); assert(info.entries.some(e => e.type === 'compaction'), 'Pi did not persist compaction')
    const after = await client.request('run', sessionId, { text: '按编号0、1、2、3顺序列出之前资料中所有MARKER的secret，只列出四个原始值。', tools: [], cwd: evidence, model: modelChoice(qwenIq4Model) }, randomUUID())
    assert(markers.every(s => after.at(-1).text.includes(s)), 'Compaction lost markers')
    compaction = { actualPi: true, retainedMarkers: markers.length, modelCalls: compactCalls, phases }
    console.log('Pi compaction preserved all 4 markers using IQ4')
  } finally { clearTimeout(compactTimer); await client.close() }
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualModel: true, model: qwenIq4Model.model, metrics, compaction, pi: { phase: completed.phase, model: completed.model, tools: view.steps.map(t => t.tool), desktopBackend: 'explicit read-only fixture' }, records }, null, 2))
  console.log('Qwen 27B IQ4 real text, vision, tools and Pi routing passed: ' + evidence)
} finally { await agent?.close(); await ai.close() }
