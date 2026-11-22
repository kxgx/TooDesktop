import { mkdirSync, writeFileSync, readFileSync, readdirSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentService } from '../packages/agent/service.ts'
import { LocalAIService } from '../packages/ai/service.ts'
import { ModelRouter } from '../packages/ai/model-router.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { defaultSettings } from '../packages/contracts/index.ts'

const root = resolve(import.meta.dirname, '..')
const candidate = readdirSync(join(root, '.data')).filter(name => name.startsWith('assistant-check-') && existsSync(join(root, '.data', name, 'assistant-result.json'))).sort().at(-1)
if (!candidate) throw Error('先运行 assistant:check，使用已由 Electron 解码校验的合成图片样例')
const imagePath = join(root, '.data', candidate, 'vision-sample.jpg')
const bytes = readFileSync(imagePath)
const evidence = join(root, '.data', `assistant-vision-${Date.now()}`); mkdirSync(evidence, { recursive: true })
const resources = new InferenceResources(), runtime = new LocalModelRuntime(root), started = Date.now(), imageCounts = []
const ai = new LocalAIService(join(evidence, 'ai'), runtime, resources, () => {}, () => {})
const realChat = ai.chat.bind(ai)
ai.chat = (...args) => { imageCounts.push(args[0].messages.reduce((sum, message) => sum + (message.images?.length || 0), 0)); return realChat(...args) }
const router = new ModelRouter(join(evidence, 'models'), ai, resources, { encrypt() { throw Error('No external credentials in local vision check') }, decrypt() { throw Error('No external credentials') } })
const service = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, { snapshot: () => ({ settings: defaultSettings, displays: [], assets: [], generationJobs: [] }), request: async () => { throw Error('No desktop mutation in vision check') } }, update => { const task = update.overview.tasks[0]; if (task && task.stage !== service.lastStage) { service.lastStage = task.stage; console.log(task.stage) } }, () => {}, {
  async reveal() {}, async folder() {},
  // This fixed synthetic JPEG was decoded, normalized and captured by assistant:check.
  image(input) { assert.ok(input.equals(bytes)); return { bytes, width: 1600, height: 800, thumbnail: 'data:image/jpeg;base64,' + bytes.toString('base64') } }
}, router)
try {
  const session = await service.command({ type: 'assistant.create' })
  const file = await service.command({ type: 'assistant.import', sessionId: session.id, name: '视觉验证.jpg', base64: bytes.toString('base64') })
  const answers = []
  for (const [text, attachments] of [['直接看图片，用一句中文描述左右两个物体分别是什么颜色、什么形状。不需要文件工具。', [file.id]], ['根据刚才那张图片，右边的物体是什么颜色和形状？简短回答。', []]]) {
    const task = await service.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text, attachments, tools: [], desktopReference: false, modelId: 'managed-qwen', modelRevision: 1 })
    while (!['completed', 'failed', 'cancelled'].includes(service.overview().tasks.find(item => item.id === task.id)?.phase)) {
      if (Date.now() - started > 600000) { await service.command({ type: 'assistant.cancel', taskId: task.id }); throw Error('真实看图验证超时') }
      await new Promise(resolve => setTimeout(resolve, 500))
    }
    const completed = service.overview().tasks.find(item => item.id === task.id)
    assert.equal(completed.phase, 'completed', completed.error)
    const view = await service.command({ type: 'assistant.open', sessionId: session.id })
    const answer = view.messages.filter(message => message.taskId === task.id && message.role === 'assistant').map(message => message.text).join('\n')
    answers.push(answer); console.log(answer)
  }
  assert.match(answers[0], /红/); assert.match(answers[0], /方/); assert.match(answers[0], /蓝/); assert.match(answers[0], /圆/)
  assert.match(answers[1], /蓝/); assert.match(answers[1], /圆/)
  assert.equal(imageCounts.length, 2); assert.deepEqual(imageCounts, [1, 1])
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualModel: true, model: ai.model, durationMs: Date.now() - started, sourceFixture: imagePath, imageCounts, answers }, null, 2))
  console.log('真实本地 Qwen 看图及图片历史验证通过：' + evidence)
} finally { await service.close(); await ai.close() }
