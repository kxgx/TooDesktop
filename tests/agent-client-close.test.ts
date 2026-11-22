import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, test } from 'vitest'
import { AgentClient, AgentClosedError } from '../packages/agent/client.ts'

/**
 * Closing a host that is still starting (a newer one replaces it when the character or settings change) is not a
 * failure: the waiting start gets AgentClosedError and nothing is recorded as a fault (it used to be reported as
 * “助手进程意外退出” with a crash diagnostic).
 */
const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })

test('closing a host while it starts is quiet', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'agent-close-')); dirs.push(dir)
  // A host that takes a while to load and leaves (with a failure code) when TooDesktop disconnects.
  writeFileSync(join(dir, 'host.cjs'), `process.on('disconnect', () => process.exit(1)); setTimeout(() => {}, 30000)`)
  const faults: unknown[] = []
  const client = new AgentClient(dir, { node: process.execPath, host: join(dir, 'host.cjs') }, details => faults.push(details))
  const starting = client.start()
  await new Promise(r => setTimeout(r, 300))
  await client.close()
  await expect(starting).rejects.toBeInstanceOf(AgentClosedError)
  expect(faults).toEqual([])
})

test('a host that dies on its own is still reported', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'agent-close-')); dirs.push(dir)
  writeFileSync(join(dir, 'host.cjs'), `setTimeout(() => process.exit(3), 200)`)
  const faults: { stage?: string; code?: number }[] = []
  const client = new AgentClient(dir, { node: process.execPath, host: join(dir, 'host.cjs') }, details => faults.push(details as { stage?: string; code?: number }))
  await expect(client.start()).rejects.toThrow('助手进程意外退出')
  expect(faults.map(f => [f.stage, f.code])).toEqual([['initialize', 3]])
})
