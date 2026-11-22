import { cpSync, mkdtempSync, readdirSync, mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import { AgentClient } from '../packages/agent/client.ts'
const root = resolve(import.meta.dirname, '..'), stage = join(root, '.data/build/agent')
const links = readdirSync(stage, { recursive: true, withFileTypes: true }).filter(entry => entry.isSymbolicLink())
assert.equal(links.length, 0, 'Portable dependency payload must not contain development junctions')
const relocated = mkdtempSync(join(tmpdir(), 'toodesktop-agent-portable-'))
cpSync(stage, join(relocated, 'agent'), { recursive: true })
cpSync(join(root, '.runtime/node'), join(relocated, 'node'), { recursive: true })
const data = join(relocated, 'data'); mkdirSync(data)
const client = new AgentClient(data, { node: join(relocated, 'node/node.exe'), host: join(relocated, 'agent/agent-host.js') })
let count = 0
client.onMessage = message => {
  if (message.type !== 'model') return
  count++
  client.send({ type: 'delta', id: message.id, data: '独立目录已连接。' })
  client.send({ type: 'reply', id: message.id, data: { text: '独立目录已连接。', calls: [], inputTokens: 20, outputTokens: 8 } })
}
try {
  const messages = await client.request('run', randomUUID(), { text: '验证部署', tools: [], cwd: data }, randomUUID())
  assert.equal(count, 1); assert.equal(messages.at(-1).text, '独立目录已连接。')
  const evidence = join(root, '.data/build/agent-stage-result.json')
  writeFileSync(evidence, JSON.stringify({ relocated: true, fixtureModel: true, junctions: links.length, runtime: relocated, calls: count }, null, 2))
  console.log(`助手移出开发目录后启动通过。证据：${evidence}`)
} finally { await client.close() }
