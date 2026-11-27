import { it, expect } from 'vitest'
import { mkdtempSync, rmSync, symlinkSync, writeFileSync, mkdirSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { AgentService } from '../packages/agent/service.ts'
import { defaultSettings } from '../packages/contracts/index.ts'
import type { AIChatRequest, AIChatResult } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'

// 默认会话工作区：真实路径规整后仍必须位于工作区基目录之内；
// 被 junction/符号链接重定向到外部目录时必须拒绝访问。
it('拒绝被链接重定向到外部目录的默认会话工作区', async () => {
  const root = mkdtempSync(join(tmpdir(), 'too-workspace-guard-'))
  const outside = mkdtempSync(join(tmpdir(), 'too-workspace-outside-'))
  writeFileSync(join(outside, 'secret.txt'), 'outside-secret')
  const paths = { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }
  const ai = { chat: async (_request: AIChatRequest): Promise<AIChatResult> => ({ text: '已完成', calls: [], inputTokens: 1, outputTokens: 1 }) } as unknown as LocalAIService
  const service = new AgentService(root, paths, ai, { snapshot: () => ({ assets: [], displays: [], generationJobs: [], generationProjects: [], settings: defaultSettings }) as any, request: async () => { throw Error('No desktop operations') } }, () => {}, () => {})
  try {
    const session = await service.command({ type: 'assistant.create' }) as { id: string }
    const sessionDir = join(root, 'workspaces', session.id)
    mkdirSync(sessionDir, { recursive: true })
    writeFileSync(join(sessionDir, 'hello.txt'), 'ok')

    // 正常路径可用。
    const read = await service.command({ type: 'assistant.pi.directory', sessionId: session.id, action: 'read', path: 'hello.txt' }) as { text: string }
    expect(read.text).toContain('ok')

    // 把会话目录替换为指向外部目录的 junction：必须拒绝。
    rmSync(sessionDir, { recursive: true, force: true })
    symlinkSync(outside, sessionDir, 'junction')
    await expect(service.command({ type: 'assistant.pi.directory', sessionId: session.id, action: 'read', path: 'secret.txt' })).rejects.toThrow('工作区目录不可用')
    await expect(service.command({ type: 'assistant.pi.directory', sessionId: session.id, action: 'list', path: '' })).rejects.toThrow('工作区目录不可用')
  } finally {
    // 根目录含仍被服务持有的 sqlite，随临时目录自然回收（与既有套件一致）。
    rmSync(outside, { recursive: true, force: true })
  }
})
