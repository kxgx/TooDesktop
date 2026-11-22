import { describe, it, expect } from 'vitest'
import { mkdtempSync, rmSync, writeFileSync, readFileSync, existsSync, symlinkSync, mkdirSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { DatabaseSync } from 'node:sqlite'
import { WorkspaceService } from '../packages/agent/workspaces.ts'
import { AgentStore } from '../packages/agent/store.ts'
import { AgentService } from '../packages/agent/service.ts'
import { defaultSettings } from '../packages/contracts/index.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import type { AssistantSession, AIChatRequest } from '../packages/contracts/assistant.ts'

describe('persistent assistant workspaces', () => {
  it('shares actual files across sessions, detects stale edits and preserves old data through schema migration', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-project-'))
    let store: AgentStore | undefined
    try {
      const db = new DatabaseSync(join(root, 'assistant.sqlite')), legacy = randomUUID()
      db.exec('CREATE TABLE meta(version INTEGER); INSERT INTO meta VALUES(2); CREATE TABLE sessions(id TEXT PRIMARY KEY,title TEXT,updated_at TEXT,archived INTEGER DEFAULT 0);')
      db.prepare('INSERT INTO sessions VALUES(?,?,?,0)').run(legacy, '旧会话', new Date().toISOString()); db.close()
      store = new AgentStore(root); expect(store.session(legacy).workspaceId).toBeNull(); expect(existsSync(join(root, 'assistant-before-v3.sqlite'))).toBe(true)
      const service = new WorkspaceService(join(root, 'projects'), store), item = (await service.create('运营', 'managed'))!, binding = await service.binding(item.id)
      const a = store.create(item.id), b = store.create(item.id); expect(a.workspaceId).toBe(b.workspaceId)
      await service.write(binding, '材料/budget.txt', '预算 1200\n实际 900')
      const initial = await service.read(binding, '材料/budget.txt'); expect(initial.text).toContain('1200')
      await service.write(binding, '材料/budget.txt', '', initial.version, { oldText: '实际 900', newText: '实际 950' })
      await expect(service.write(binding, '材料/budget.txt', '', initial.version, { oldText: '1200', newText: '1000' })).rejects.toThrow('变化')
      expect((await service.list(binding, '', '950', true)).entries[0].line).toBe(2)
      await expect(service.write(binding, '材料/budget.txt', 'overwritten')).rejects.toThrow('已存在')
      await expect(service.write({ ...binding, writable: false }, 'blocked.txt', 'no')).rejects.toThrow('只读')
      const id = item.id; store.close(); store = new AgentStore(root)
      expect(store.session(legacy).title).toBe('旧会话'); expect(store.session(b.id).workspaceId).toBe(id)
      const reopened = new WorkspaceService(join(root, 'projects'), store); expect((await reopened.read(await reopened.binding(id), '材料/budget.txt')).text).toContain('950')
      const latest = await reopened.read(await reopened.binding(id), '材料/budget.txt')
      writeFileSync(join(binding.root, '材料/budget.txt'), '用户已修改')
      await expect(reopened.write(binding, '材料/budget.txt', 'AI覆盖', latest.version)).rejects.toThrow('变化')
      expect(readFileSync(join(binding.root, '材料/budget.txt'), 'utf8')).toBe('用户已修改')
    } finally { store?.close(); rmSync(root, { recursive: true, force: true }) }
  })
  it('rejects traversal, streams, reserved paths and directory links; relinks an unavailable external folder', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-project-')), outside = mkdtempSync(join(tmpdir(), 'too-linked-')), store = new AgentStore(root)
    try {
      let picked = outside
      const service = new WorkspaceService(join(root, 'projects'), store, { chooseFolder: async () => picked, folder: async () => {}, reveal: async () => {} })
      const managed = (await service.create('安全', 'managed'))!, binding = await service.binding(managed.id)
      for (const path of ['../escape.txt', '/escape.txt', 'C:\\escape.txt', 'safe.txt:secret', 'nul.txt', 'folder./bad.txt']) await expect(service.write(binding, path, 'no')).rejects.toThrow()
      symlinkSync(outside, join(binding.root, 'linked'), 'junction')
      await expect(service.write(binding, 'linked/no.txt', 'no')).rejects.toThrow('链接')
      expect((await service.list(binding)).entries).toHaveLength(0)
      const linked = (await service.create('关联目录', 'linked'))!
      store.saveWorkspace({ ...linked, directory: join(outside, 'missing') })
      await expect(service.binding(linked.id)).rejects.toThrow('重新关联')
      await service.relink(linked.id); expect((await service.binding(linked.id)).root).toBe(await import('node:fs/promises').then(fs => fs.realpath(outside)))
      mkdirSync(join(binding.root, 'many')); for (let i = 0; i < 151; i++) writeFileSync(join(binding.root, 'many', i + '.txt'), 'hello')
      const listing = await service.list(binding, 'many'); expect(listing.entries).toHaveLength(150); expect(listing.truncated).toBe(true)
    } finally { store.close(); rmSync(root, { recursive: true, force: true }); rmSync(outside, { recursive: true, force: true }) }
  })
  it('executes workspace tools through real Pi, freezes tasks, and refuses scope changes while queued', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-project-ipc-')); let count = 0, version = '', release: (() => void) | undefined
    const requests: AIChatRequest[] = []
    const ai = { chat: async (request: AIChatRequest) => {
      requests.push(request)
      const result = (name?: string, args = {}) => ({ text: name ? '' : '已完成', calls: name ? [{ id: randomUUID(), name, arguments: args }] : [], inputTokens: 30, outputTokens: 20 })
      switch (count++) {
        case 0: await new Promise<void>(resolve => { release = resolve }); return result('workspace_write', { path: 'report.md', text: '预算 1200' })
        case 1: return result('workspace_read', { path: 'report.md' })
        case 2: { const value = JSON.parse(request.messages.filter(message => message.role === 'tool').at(-1)!.content); version = value.version; return result('workspace_edit', { path: 'report.md', version, oldText: '1200', newText: '1300' }) }
        default: return result()
      }
    } } as unknown as LocalAIService
    const agent = new AgentService(root, { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }, ai, { snapshot: () => ({ assets: [], displays: [], generationJobs: [], settings: defaultSettings, wallpaperStatus: '' }) as any, request: async () => ({ ok: true }) }, () => {}, () => {})
    const wait = async (fn: () => boolean) => { for (let i = 0; i < 200; i++) { if (fn()) return; await new Promise(resolve => setTimeout(resolve, 50)) } throw new Error('wait expired ' + JSON.stringify({ tasks: agent.overview().tasks, count, last: requests.at(-1)?.messages.at(-1) })) }
    try {
      const project = (await agent.workspaces.create('预算工作区', 'managed'))!
      const session = await agent.command({ type: 'assistant.create', workspaceId: project.id }) as AssistantSession
      const command = { type: 'assistant.submit' as const, sessionId: session.id, requestId: randomUUID(), text: '更新预算', desktopReference: false, tools: ['workspace_write', 'workspace_read', 'workspace_edit'] as const }
      await agent.command({ ...command, tools: [...command.tools] }); await wait(() => !!release)
      await expect(agent.command({ type: 'assistant.workspace.assign', sessionId: session.id, workspaceId: null })).rejects.toThrow('先完成')
      await agent.command({ ...command, tools: [...command.tools], requestId: randomUUID(), mode: 'queue' })
      expect(agent.overview().tasks[0].workspace?.id).toBe(project.id)
      await expect(agent.command({ type: 'assistant.workspace.update', id: project.id, name: '改名', instructions: '', writable: false })).rejects.toThrow('先完成')
      release!(); await wait(() => !agent.overview().queue?.length && agent.overview().tasks.length === 2 && agent.overview().tasks.every(task => task.phase === 'completed'))
      expect((await agent.workspaces.read(await agent.workspaces.binding(project.id), 'report.md')).text).toContain('1300')
      expect(requests[0].tools.some(tool => tool.name === 'workspace_edit')).toBe(true)
      await agent.command({ type: 'assistant.workspace.assign', sessionId: session.id, workspaceId: null }); expect(agent.store.session(session.id).workspaceId).toBeNull()
    } finally { release?.(); await agent.close(); rmSync(root, { recursive: true, force: true }) }
  }, 30000)
})
