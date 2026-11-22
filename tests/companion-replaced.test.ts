import { afterEach, expect, it, vi } from 'vitest'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { Companion } from '../packages/core/companion.ts'
import { AgentClosedError } from '../packages/agent/client.ts'
import type { LocalVoice } from '../packages/ai/voice.ts'
import { managedModel } from '../packages/contracts/models.ts'

/**
 * R043 on the orb: its host can be closed and replaced while it is still loading the conversation (the persona was
 * refreshed). That is not a failure: the newer host loads the same conversation, nothing is reported, the session
 * id is kept.
 */
const cleanup: (() => void)[] = []
afterEach(() => cleanup.splice(0).forEach(fn => fn()))

it('loads the conversation in the newer host when the first one is replaced meanwhile', async () => {
  const root = mkdtempSync(join(tmpdir(), 'too-companion-replaced-')); cleanup.push(() => rmSync(root, { recursive: true, force: true }))
  const session = randomUUID()
  writeFileSync(join(root, 'session.json'), JSON.stringify({ id: session }))
  const voice = { snapshot: () => ({ phase: 'ready', stage: 'ready', referenceReady: true, completedBytes: 0, totalBytes: 0 }), synthesize: vi.fn(), transcribe: vi.fn(), stop: vi.fn(), close: vi.fn(async () => {}), install: vi.fn(), cancelInstall: vi.fn(), enroll: vi.fn() }
  let closeFirst!: () => void
  const message = { id: randomUUID(), role: 'assistant', text: '你好呀', timestamp: Date.now() }
  const host = (open: (c: { sessionId: string }) => Promise<unknown>) => ({
    overview: () => ({ ready: true, detail: 'fixture', sessions: [], tasks: [], models: [managedModel] }),
    command: vi.fn(async (c: { type: string; sessionId: string }) => c.type === 'assistant.open' ? open(c) : undefined),
    clearHistory: vi.fn(async () => {}), close: vi.fn(async () => { closeFirst?.() }),
  })
  // The first host never answers: closing it rejects the pending open, as AgentClient does now.
  const first = host(() => new Promise((_, reject) => { closeFirst = () => reject(new AgentClosedError()) }))
  const second = host(async c => ({ sessionId: c.sessionId, messages: [message], steps: [], questions: [] }))
  const hosts = [first, second], report = vi.fn()
  const companion = new Companion({ root, voice: voice as unknown as LocalVoice, agent: () => hosts.shift() as any, changed: vi.fn(), report, installedGames: async () => [], chooseReference: async () => undefined })
  const loading = companion.initialize()
  await vi.waitFor(() => expect(first.command).toHaveBeenCalled())
  companion.refreshPersona()
  await loading
  expect(second.command).toHaveBeenCalledWith(expect.objectContaining({ type: 'assistant.open', sessionId: session }))
  expect(companion.snapshot().messages.map(m => m.text)).toEqual(['你好呀'])
  expect(report).not.toHaveBeenCalled()
})
