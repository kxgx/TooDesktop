import { test, expect } from 'vitest'
import { mkdtemp, mkdir, writeFile, rm, symlink } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { previewFile, servePreview } from '../packages/agent/browser-preview.ts'
import { browserOpen, browserAction } from '../packages/contracts/browser.ts'
import { z } from 'zod'

test('browser targets remain visible to local tool templates while execution requires exactly one valid target', () => {
  const schema = z.toJSONSchema(browserOpen, { io: 'input' })
  expect(schema.type).toBe('object')
  expect(Object.keys(schema.properties!)).toEqual(['url', 'path', 'fileId'])
  expect(schema.anyOf).toBeUndefined()
  for (const input of [{ url: 'http://127.0.0.1:5173' }, { path: 'dist/index.html' }, { fileId: '185bc8ce-4c6d-46bb-91a1-70a60f576bbd' }]) expect(browserOpen.parse(input)).toEqual(input)
  for (const input of [{}, { url: '' }, { fileId: 'guessed' }, { url: 'https://example.com', path: 'index.html' }, { path: 'index.html', extra: true }]) expect(browserOpen.safeParse(input).success).toBe(false)
})

test('preview serves actual HTML and relative code, rejects traversal, hidden files, links and unauthenticated paths', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-browser-')), outside = await mkdtemp(join(tmpdir(), 'too-browser-out-'))
  let server: Awaited<ReturnType<typeof servePreview>> | undefined
  try {
    await mkdir(join(root, 'game'))
    await writeFile(join(root, 'game/index.html'), '<title>游戏</title><script src="app.js"></script>')
    await writeFile(join(root, 'game/app.js'), 'document.body.dataset.ready="yes"')
    await writeFile(join(root, '.env'), 'private')
    await writeFile(join(outside, 'secret.txt'), 'private')
    await symlink(outside, join(root, 'linked'), 'junction')
    server = await servePreview(root, 'game/index.html')
    expect(await (await fetch(server.url)).text()).toContain('<title>游戏</title>')
    expect(await (await fetch(new URL('app.js', server.url))).text()).toContain('dataset.ready')
    expect((await fetch(new URL('/', server.url))).status).toBe(404)
    expect((await fetch(server.url, { method: 'POST' })).status).toBe(405)
    expect((await fetch(new URL('../.env', server.url))).status).toBe(404)
    expect((await fetch(new URL('../linked/secret.txt', server.url))).status).toBe(404)
    await expect(previewFile(root, '../secret.txt')).rejects.toThrow()
    await expect(previewFile(root, 'linked/secret.txt')).rejects.toThrow('链接')
    await expect(previewFile(root, '.env')).rejects.toThrow('隐藏')
    expect(browserOpen.safeParse({ url: 'https://example.com', path: 'game/index.html' }).success).toBe(false)
    expect(browserAction.safeParse({ action: 'evaluate', code: 'process.exit()' }).success).toBe(false)
    expect(browserAction.safeParse({ action: 'click', ref: 1 }).success).toBe(false)
    expect(browserAction.safeParse({ action: 'close', ref: 1 }).success).toBe(false)
  } finally { server?.close(); await rm(root, { recursive: true, force: true }); await rm(outside, { recursive: true, force: true }) }
})
