// Run through browser-iq4-check.mjs with the normal development app idle and closed.
import { app, BrowserWindow } from 'electron'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { createServer } from 'node:http'
import assert from 'node:assert/strict'
import { z } from 'zod'
import { LocalAIService } from '../packages/ai/service.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { ModelRouter, modelChoice } from '../packages/ai/model-router.ts'
import { qwenIq4Model } from '../packages/contracts/models.ts'
import { browserOpen } from '../packages/contracts/browser.ts'
import { defaultSettings } from '../packages/contracts/index.ts'
import { AgentService } from '../packages/agent/service.ts'
import type { FilePort } from '../packages/agent/files.ts'
import { AssistantBrowser } from '../apps/desktop/main/assistant-browser.ts'

const root = resolve(process.cwd()), evidence = process.env.TOO_BROWSER_CHECK_DATA!
assert(evidence); mkdirSync(evidence, { recursive: true }); app.setPath('userData', join(evidence, 'electron'))
async function main() {
await app.whenReady()
const window = new BrowserWindow({ show: false, width: 1000, height: 700, webPreferences: { sandbox: true } })
const browser = new AssistantBrowser(() => window)
const resources = new InferenceResources(), ai = new LocalAIService(join(root, '.data/app/ai'), new LocalModelRuntime(root), resources, () => {}, () => {})
const router = new ModelRouter(join(evidence, 'models'), ai, resources, { encrypt() { throw Error('No remote models') }, decrypt() { throw Error('No remote models') } })
const server = createServer((_req, res) => { res.setHeader('Content-Type', 'text/html; charset=utf-8'); res.end('<!doctype html><meta charset="utf-8"><title>本地网页验收</title><h1>浏览器测试</h1><p id="state">等待操作</p><button onclick="document.querySelector(\'#state\').textContent=\'完成标记 maple-5731\';this.disabled=true">确认测试</button>') })
await new Promise<void>(r => server.listen(0, '127.0.0.1', r))
const url = `http://127.0.0.1:${(server.address() as { port: number }).port}`
let agent: AgentService | undefined
try {
  const targets = [{ url }, { path: 'dist/index.html' }, { fileId: randomUUID() }], direct = []
  for (const target of targets) {
    const result = await router.chat({ messages: [{ role: 'user', content: `请调用browser_open打开这个目标：${JSON.stringify(target)}。只调用一次，不添加其他目标参数。` }], tools: [{ name: 'browser_open', description: '打开网页，url、path、fileId必须三选一。', parameters: z.toJSONSchema(browserOpen, { io: 'input' }) }], maxTokens: 2048 }, modelChoice(qwenIq4Model), AbortSignal.timeout(120000), () => {}, () => {})
    assert.equal(result.calls.length, 1); assert.equal(result.calls[0].name, 'browser_open'); assert.deepEqual(browserOpen.parse(result.calls[0].arguments), target)
    direct.push({ targetKind: Object.keys(target)[0], passed: true }); console.log('Actual IQ4 target passed: ' + Object.keys(target)[0])
  }
  agent = new AgentService(join(evidence, 'assistant'), { node: join(root, '.runtime/node/node.exe'), host: join(root, 'out/main/agent-host.js') }, ai, { snapshot: () => ({ settings: defaultSettings, displays: [], assets: [], generationJobs: [] }) as any, request: async () => { throw Error('No desktop mutations') } }, () => {}, () => {}, { browser } as FilePort, router)
  const session = await agent.command({ type: 'assistant.create' }) as { id: string }
  const task = await agent.command({ type: 'assistant.submit', sessionId: session.id, requestId: randomUUID(), text: `打开 ${url} ，点击“确认测试”，再用browser_read读取网页并告诉我完成标记。`, tools: ['browser_open', 'browser_action', 'browser_read'], desktopReference: false, modelId: qwenIq4Model.id, modelRevision: 1 }) as { id: string }
  const deadline = Date.now() + 180000
  while (!['completed', 'failed', 'cancelled'].includes(agent.overview().tasks.find(t => t.id === task.id)!.phase)) {
    if (Date.now() > deadline) { await agent.command({ type: 'assistant.cancel', taskId: task.id }); throw Error('Pi browser check timed out') }
    await new Promise(r => setTimeout(r, 300))
  }
  const completed = agent.overview().tasks.find(t => t.id === task.id)!, steps = agent.store.steps(session.id)
  assert.equal(completed.phase, 'completed', completed.error)
  for (const name of ['browser_open', 'browser_action', 'browser_read']) assert(steps.some(s => s.tool === name && s.state === 'completed'), 'Missing ' + name)
  assert(steps.every(s => s.state === 'completed'), 'Unexpected failed tool')
  const page = await browser.read(session.id, false); assert(page.page.text.includes('完成标记 maple-5731'))
  writeFileSync(join(evidence, 'result.json'), JSON.stringify({ actualModel: qwenIq4Model.model, actualPi: true, actualElectronBrowser: true, direct, phase: completed.phase, tools: steps.map(s => ({ name: s.tool, state: s.state })), marker: 'maple-5731' }, null, 2))
  console.log('Actual IQ4 + Pi + Electron open/click/read passed: ' + evidence)
} catch (error) { console.error(error); process.exitCode = 1 } finally {
  await agent?.close(); await ai.close(); await browser.close(); server.closeAllConnections(); server.close(); window.destroy()
}
app.exit(process.exitCode ? 1 : 0)
}
void main().catch(error => { console.error(error); app.exit(1) })
