import { mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentService } from '../packages/agent/service.ts'
import { LocalAIService } from '../packages/ai/service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { defaultSettings } from '../packages/contracts/index.ts'

const root = resolve(import.meta.dirname, '..'), evidence = join(root, '.data', `assistant-foundation-model-${Date.now()}`)
mkdirSync(evidence, { recursive: true })
// Synthetic source documents; actual PDF parsing, Pi, inference and file writes.
function pdf() {
  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> >> /Contents 4 0 R >>', '', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> >> /Contents 6 0 R >>', '', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
  for (const [index, value] of [[3, 'Project A: budget 1200, actual 900.'], [5, 'Project B: budget 800, actual 750.']]) { const stream = `BT /F1 12 Tf 72 720 Td (${value}) Tj ET`; objects[index] = `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream` }
  let text = '%PDF-1.4\n'; const offsets = [0]
  objects.forEach((object, i) => { offsets.push(text.length); text += `${i + 1} 0 obj\n${object}\nendobj\n` })
  const start = text.length
  return Buffer.from(text + `xref\n0 8\n0000000000 65535 f \n${offsets.slice(1).map(offset => `${String(offset).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n${start}\n%%EOF`)
}
const ai = new LocalAIService(join(evidence, 'ai'), new LocalModelRuntime(root), new InferenceResources(), () => {}, () => {})
let phase = '', answered = 0
const agent = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, { snapshot: () => ({ assets: [], displays: [], generationJobs: [], settings: defaultSettings, wallpaperStatus: '' }), request: async () => { throw new Error('This check never changes the desktop') } }, update => { const task = update.overview.tasks[0]; if (task && task.stage !== phase) { phase = task.stage; console.log(phase) } }, () => {})
const started = Date.now()
try {
  const session = await agent.command({ type: 'assistant.create' })
  const files = [await agent.command({ type: 'assistant.import', sessionId: session.id, name: 'budget.pdf', base64: pdf().toString('base64') }), await agent.command({ type: 'assistant.import', sessionId: session.id, name: '补充说明.txt', base64: Buffer.from('数字单位为人民币元。A 项目已交付，B 项目需要下周复核。').toString('base64') })]
  await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text: '请根据这两份附件生成一份中文 Markdown 项目总结。先建立任务步骤，读取 budget.pdf 全部两页和补充说明。报告对象还没决定，请用提问工具问我给谁看；等我回答后，计算总预算、实际支出和节约额，引用文件名与页码，把下一步写进去，并使用文件工具保存项目总结.md。不能只在聊天里回复。完成后更新步骤状态。', attachments: files.map(file => file.id), tools: ['files_list', 'file_read', 'file_write', 'ask_user', 'task_plan'], desktopReference: false })
  while (!['completed', 'failed', 'cancelled'].includes(agent.overview().tasks[0]?.phase)) {
    if (Date.now() - started > 600000) { await agent.command({ type: 'assistant.cancel', taskId: agent.overview().tasks[0].id }); throw new Error('Live check exceeded 10 minutes') }
    const question = agent.store.questions(session.id).find(question => question.state === 'pending')
    if (question) { answered++; await agent.command({ type: 'assistant.answer', sessionId: session.id, questionId: question.id, text: '给项目负责人看，简短总结。', requestId: randomUUID() }) }
    await new Promise(resolve => setTimeout(resolve, 250))
  }
  const task = agent.overview().tasks[0], view = await agent.command({ type: 'assistant.open', sessionId: session.id }), output = agent.store.files(session.id).find(file => file.kind === 'output')
  assert.equal(task.phase, 'completed', task.error); assert.ok(output, 'Model must create an actual artifact'); assert.ok(answered > 0, 'Model must ask and consume an answer')
  const report = await agent.files.read(session.id, output.id)
  const numericText = report.text.replace(/(?<=\d)[,，](?=\d{3}\b)/g, '')
  assert.ok(numericText.includes('2000') && numericText.includes('1650') && numericText.includes('350'), 'Report must contain verified totals')
  assert.ok(report.text.includes('budget.pdf') && report.text.includes('下周'), 'Report must cite input and include next step')
  assert.ok(view.steps.filter(step => step.tool === 'file_read').length >= 3, 'Both PDF pages and the text attachment must be read')
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualInference: true, actualPDF: true, durationMs: Date.now() - started, answered, tools: view.steps.map(step => ({ tool: step.tool, state: step.state })), output, report: report.text }, null, 2))
  console.log(`真实本地资料 → 提问 → 成果验证通过：${evidence}`)
} finally { await agent.close(); await ai.close() }
