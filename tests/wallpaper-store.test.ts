import { afterEach, describe, expect, it } from 'vitest'
import { mkdtempSync, writeFileSync, rmSync, readdirSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { Store } from '../packages/core/store.ts'
import { commandSchema, type EventDraft } from '../packages/contracts/index.ts'
import { DatabaseSync } from 'node:sqlite'
import { createAction } from '../packages/events/animation.ts'
import { normalizeTimeline } from '../packages/events/timeline.ts'
const roots: string[] = [], stores: Store[] = []
const metadata = { width: 1280, height: 720, durationMs: 8000, thumbnail: Buffer.from('decoded by test adapter') }
function setup() { const root = mkdtempSync(join(tmpdir(), 'too-store-test-')); roots.push(root); const store = new Store(join(root, 'data')); stores.push(store); const file = join(root, 'movie.webm'); writeFileSync(file, 'test media, probe supplied separately'); return { root, store, file } }
afterEach(() => { for (const s of stores.splice(0)) s.close(); for (const r of roots.splice(0)) rmSync(r, { recursive: true, force: true }) })
describe('wallpaper persistence and published snapshots', () => {
  it('backs up schema 6 before storing stable editor tracks and reopens them intact', () => {
    const { store } = setup()
    const legacy: EventDraft = { id: randomUUID(), name: 'legacy', assetId: null, durationMs: 8000, actions: [createAction('show-desktop', 0)], fit: 'cover', muted: true }
    store.saveDraft(legacy)
    const old = new DatabaseSync(join(store.root, 'too-desktop.sqlite'))
    old.prepare("UPDATE meta SET value='6' WHERE key='schema'").run(); old.close()
    const upgraded = new Store(store.root); stores.push(upgraded)
    const backup = new DatabaseSync(join(store.root, 'too-desktop.before-schema7.sqlite'), { readOnly: true })
    expect(backup.prepare("SELECT value FROM meta WHERE key='schema'").get()).toMatchObject({ value: '6' })
    expect(backup.prepare('SELECT id FROM drafts').get()).toMatchObject({ id: legacy.id }); backup.close()
    const next = normalizeTimeline(upgraded.drafts()[0].spec)
    next.tracks![0].locked = true; upgraded.saveDraft(next)
    const reopened = new Store(store.root); stores.push(reopened)
    expect(reopened.drafts()[0].spec).toEqual(next)
  })
  it('rolls back an undecodable import without creating an asset or leaving partial files', async () => {
    const { store, file } = setup()
    await expect(store.importFile(file, async () => { throw new Error('cannot decode') })).rejects.toThrow('cannot decode')
    expect(store.assets()).toEqual([])
    expect(readdirSync(join(store.root, 'assets'))).toEqual([])
  })
  it('keeps published revisions immutable across edits and a database reopen', async () => {
    const { store, file } = setup(), asset = await store.importFile(file, async () => metadata)
    const spec: EventDraft = { id: randomUUID(), name: '演出一', assetId: asset.id, durationMs: 7000, actions: [{ id: randomUUID(), kind: 'hide-icons', atMs: 1000 }], fit: 'cover', muted: true }
    const first = store.publish(spec)
    spec.actions[0].atMs = 3000; spec.name = '修改后的演出'
    store.saveDraft(spec)
    const second = store.publish(spec)
    store.saveSettings({ ...store.settings(), wallpaperId: asset.id, wallpaperLayout: 'per-display', wallpaperFit: 'contain', wallpaperDisplayId: 'screen-2', wallpaperAssignments: [{ displayId: 'screen-2', assetId: asset.id }], rotationIds: [asset.id], rotationMinutes: 5 })
    const reopened = new Store(store.root); stores.push(reopened)
    expect(reopened.revision(first.revisionId).spec.actions[0].atMs).toBe(1000)
    expect(reopened.revision(first.revisionId).spec.name).toBe('演出一')
    expect(reopened.revision(second.revisionId).revision).toBe(2)
    expect(reopened.drafts()[0].spec.name).toBe('修改后的演出')
    expect(reopened.settings().wallpaperId).toBe(asset.id)
    expect(reopened.settings()).toMatchObject({ wallpaperLayout: 'per-display', wallpaperFit: 'contain', wallpaperDisplayId: 'screen-2', wallpaperAssignments: [{ displayId: 'screen-2', assetId: asset.id }] })
    reopened.deleteDraft(spec.id)
    expect(reopened.revision(first.revisionId).spec.assetId).toBe(asset.id)
  })
  it('allows incomplete drafts but rejects publishing invalid action time or image media', async () => {
    const { store, file, root } = setup(), asset = await store.importFile(file, async () => metadata)
    const spec: EventDraft = { id: randomUUID(), name: '', assetId: null, durationMs: 2000, actions: [], fit: 'contain', muted: true }
    store.saveDraft(spec)
    expect(() => store.publish(spec)).toThrow()
    Object.assign(spec, { name: 'invalid', assetId: asset.id, actions: [{ id: randomUUID(), kind: 'show-desktop', atMs: 2000 }] })
    expect(() => store.publish(spec)).toThrow()
    const picture = join(root, 'picture.png'); writeFileSync(picture, 'fake image')
    const image = await store.importFile(picture, async () => ({ ...metadata, durationMs: null }))
    Object.assign(spec, { assetId: image.id, actions: [] })
    expect(() => store.publish(spec)).toThrow('视频')
    expect(store.published()).toEqual([])
  })
  it('rejects arbitrary path and action injection at the command boundary', () => {
    const { store } = setup()
    expect(() => store.assetPath('../../passwords')).toThrow()
    expect(commandSchema.safeParse({ type: 'wallpaper.apply', assetId: 'C:\\Windows\\system32\\cmd.exe' }).success).toBe(false)
    expect(commandSchema.safeParse({ type: 'event.trigger', revisionId: randomUUID(), script: 'powershell' }).success).toBe(false)
  })
})
