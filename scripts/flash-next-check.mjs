import { mkdirSync, readFileSync, writeFileSync, readdirSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { LocalAIService } from '../packages/ai/service.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { ModelRouter, modelChoice } from '../packages/ai/model-router.ts'
import { flashNextModel } from '../packages/contracts/models.ts'
import { AgentService } from '../packages/agent/service.ts'
import { defaultSettings } from '../packages/contracts/index.ts'

const root = resolve(import.meta.dirname, '..'), evidence = join(root, '.data', 'flash-next-check-' + Date.now())
mkdirSync(evidence, { recursive: true })
const resources = new InferenceResources(), metrics = [], records = []
const ai = new LocalAIService(join(root, '.data/app/ai'), new LocalModelRuntime(root), resources, () => {}, (level, message, details) => { records.push({ level, message, details }); if (message === 'Flash-Next 引擎') console.log(details.line) })
const router = new ModelRouter(join(evidence, 'models'), ai, resources, { encrypt() { throw Error('No remote credentials') }, decrypt() { throw Error('No remote credentials') } })
let lastStage = ''
const progress = stage => { if (stage !== lastStage) { lastStage = stage; console.log(stage) } }
async function chat(name, messages, tools = []) {
  const begin = Date.now(); let first
  const result = await router.chat({ messages, tools, maxTokens: 2048 }, modelChoice(flashNextModel), AbortSignal.timeout(20 * 60 * 1000), () => { first ??= Date.now() }, progress)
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
  const task = await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text: '调用桌面状态工具，告诉我目前有几个显示器。', tools: ['desktop_status'], desktopReference: false, modelId: flashNextModel.id, modelRevision: 1 })
  const deadline = Date.now() + 10 * 60 * 1000
  while (!['completed', 'failed', 'cancelled'].includes(agent.overview().tasks.find(t => t.id === task.id)?.phase)) { if (Date.now() > deadline) { await agent.command({ type: 'assistant.cancel', taskId: task.id }); throw Error('Pi validation timed out') }; await new Promise(r => setTimeout(r, 500)) }
  const completed = agent.overview().tasks.find(t => t.id === task.id); assert.equal(completed.phase, 'completed', completed.error); assert.equal(completed.model.id, flashNextModel.id)
  const view = await agent.command({ type: 'assistant.open', sessionId: session.id }); assert.ok(view.steps.some(t => t.tool === 'desktop_status' && t.state === 'completed'))
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualModel: true, model: flashNextModel.model, metrics, pi: { phase: completed.phase, model: completed.model, tools: view.steps.map(t => t.tool), desktopBackend: 'explicit read-only fixture' }, records }, null, 2))
  console.log('Flash-Next real text, vision, tools and Pi routing passed: ' + evidence)
} finally { await agent?.close(); await ai.close() }
