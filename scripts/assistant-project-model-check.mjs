import { mkdirSync, writeFileSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentService } from '../packages/agent/service.ts'
import { LocalAIService } from '../packages/ai/service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { defaultSettings } from '../packages/contracts/index.ts'
const root = resolve(import.meta.dirname, '..'), evidence = join(root, '.data', `assistant-project-model-${Date.now()}`)
mkdirSync(evidence, { recursive: true })
const ai = new LocalAIService(join(evidence, 'ai'), new LocalModelRuntime(root), new InferenceResources(), () => {}, () => {})
let last = ''
const agent = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, { snapshot: () => ({ assets: [], displays: [], generationJobs: [], settings: defaultSettings, wallpaperStatus: '' }), request: async () => { throw Error('No desktop changes in this check') } }, update => { const stage = update.overview.tasks[0]?.stage; if (stage && last !== stage) { console.log(stage); last = stage } }, () => {})
async function run(session, text) {
  const task = await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text, desktopReference: false, tools: ['workspace_list', 'workspace_search', 'workspace_read', 'workspace_write', 'workspace_edit'] })
  const start = Date.now()
  while (!['completed', 'failed', 'cancelled'].includes(agent.store.task(task.id).phase)) {
    if (Date.now() - start > 300000) { await agent.command({ type: 'assistant.cancel', taskId: task.id }); throw Error('Actual model check exceeded five minutes') }
    await new Promise(resolve => setTimeout(resolve, 250))
  }
  const result = agent.store.task(task.id); assert.equal(result.phase, 'completed', result.error)
  return await agent.command({ type: 'assistant.open', sessionId: session.id })
}
try {
  const workspace = await agent.command({ type: 'assistant.workspace.create', name: '预算验收工作区', storage: 'managed' })
  const binding = await agent.workspaces.binding(workspace.id)
  await agent.workspaces.write(binding, '资料/预算.txt', '项目A预算：1200元\n项目A实际：900元\n')
  const first = await agent.command({ type: 'assistant.create', workspaceId: workspace.id })
  const view = await run(first, '请在当前工作区先用搜索工具找到预算资料，再读取文件，用 workspace_edit 把项目A预算从1200元改为1300元，实际900元不变。必须使用读取返回的version精确编辑。然后用workspace_write在工作区根目录新建汇总.md，写出预算1300元、实际900元、剩余400元和资料路径。不用提问，完成后说明真实改动。')
  assert.match((await agent.workspaces.read(binding, '资料/预算.txt')).text, /1300/)
  const report = await agent.workspaces.read(binding, '汇总.md'); assert.match(report.text, /400/)
  for (const tool of ['workspace_search', 'workspace_read', 'workspace_edit', 'workspace_write']) assert.ok(view.steps.some(step => step.tool === tool && step.state === 'completed'), tool)
  const second = await agent.command({ type: 'assistant.create', workspaceId: workspace.id })
  const next = await run(second, '读取工作区已有的汇总.md，告诉我预算、实际与剩余金额。不修改文件。')
  assert.ok(next.steps.some(step => step.tool === 'workspace_read' && step.state === 'completed'))
  assert.ok(next.messages.some(message => message.role === 'assistant' && message.text.includes('400')))
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualInference: true, workspace, tools: view.steps.map(step => ({ tool: step.tool, state: step.state })), secondSessionReadsSharedFile: true, report: report.text }, null, 2))
  console.log(`真实 Qwen 工作区搜索 → 读取 → 精确编辑 → 新文件 → 跨会话复用通过：${evidence}`)
} finally { await agent.close(); await ai.close() }
