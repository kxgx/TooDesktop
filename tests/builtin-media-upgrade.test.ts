import { it, expect } from 'vitest'
import { mkdtempSync, rmSync, readFileSync, writeFileSync, readdirSync } from 'node:fs'
import { createWriteStream } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { DatabaseSync } from 'node:sqlite'
import { pipeline } from 'node:stream/promises'
import yazl from 'yazl'
import { Store } from '../packages/core/store.ts'
import { EventPackageService } from '../packages/events/archive.ts'
import { ensureBuiltinEvents } from '../packages/events/builtin.ts'
import { createAction } from '../packages/events/animation.ts'

const hash = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex')
const oldBytes = Buffer.from('known original video'), newBytes = Buffer.from('approved replacement video')
const info = { width: 1344, height: 768, durationMs: 15100, thumbnail: Buffer.from('old preview') }
async function fixture() {
  const root = mkdtempSync(join(tmpdir(), 'too-builtin-media-')), store = new Store(root)
  const oldPath = join(root, 'old.mp4'), newPath = join(root, 'new.mp4')
  writeFileSync(oldPath, oldBytes); writeFileSync(newPath, newBytes)
  const asset = await store.importFile(oldPath, async () => info, 'sample')
  const spec = { id: randomUUID(), name: '晴日学园 · 擦擦', assetId: asset.id, durationMs: 15084, actions: [createAction('show-desktop', 0)], fit: 'cover' as const, muted: true }
  store.importEvent(spec, 'published', undefined, true)
  store.saveDraft({ ...spec, name: '用户改名', durationMs: 10000 })
  const state = store.desktopState(); state.favoriteOutfitIds = ['academy-v1']; state.selectedOutfitId = 'academy-v1'; state.outfitAssignments = [{ item: { kind: 'asset', id: asset.id }, outfitId: 'academy-v1' }]
  state.profiles.tuling.current = { kind: 'asset', id: asset.id }; state.profiles.tuling.playlists[0].items = [{ kind: 'asset', id: asset.id }]
  store.saveDesktopState(state)
  const files = [{ path: newPath, previousSha256: hash(oldBytes), sha256: hash(newBytes) }], key = 'academy-2k-v1:' + spec.id
  const probe = async (id: string) => { expect(readFileSync(store.assetPath(id))).toEqual(newBytes); return { ...info, width: 2560, height: 1440, thumbnail: Buffer.from('2K preview') } }
  const cleanup = () => { store.close(); rmSync(root, { recursive: true, force: true }) }
  return { root, store, asset, spec, state, files, key, probe, cleanup }
}

it('upgrades known builtin media once, keeps identities/scripts/queues, and retains original bytes and preview for recovery', async () => {
  const f = await fixture(), original = f.store.assetPath(f.asset.id), thumbnail = f.store.assetPath(f.asset.id, true), drafts = f.store.drafts(), published = f.store.published()
  try {
    await f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, f.probe, new AbortController().signal)
    const next = f.store.asset(f.asset.id)
    expect(next).toMatchObject({ ...f.asset, bytes: newBytes.length, width: 2560, height: 1440, url: expect.stringContaining('?v='), thumbnail: expect.stringContaining('?v=') })
    expect(readFileSync(f.store.assetPath(next.id))).toEqual(newBytes)
    expect(readFileSync(f.store.assetPath(next.id, true)).toString()).toBe('2K preview')
    expect(readFileSync(original)).toEqual(oldBytes); expect(readFileSync(thumbnail).toString()).toBe('old preview')
    expect(f.store.drafts()).toEqual(drafts); expect(f.store.published()).toEqual(published); expect(f.store.desktopState()).toEqual(f.state)
    const db = new DatabaseSync(join(f.root, 'too-desktop.sqlite'), { readOnly: true })
    try {
      const row = db.prepare('SELECT value FROM meta WHERE key=?').get('builtin-media:' + f.key) as { value: string }
      const record = JSON.parse(row.value); expect(record.staged[0].before.file).toBe(f.asset.id + '.mp4'); expect(record.staged[0].before.asset).toEqual(f.asset)
    } finally { db.close() }
    await f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, async () => { throw Error('must not probe twice') }, new AbortController().signal)
    expect(f.store.assets()).toHaveLength(1)
  } finally { f.cleanup() }
})

it('leaves user-altered media untouched even when the builtin marker and event identity still match', async () => {
  const f = await fixture()
  try {
    writeFileSync(f.store.assetPath(f.asset.id), 'user replacement')
    await f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, async () => { throw Error('must not replace user bytes') }, new AbortController().signal)
    expect(f.store.asset(f.asset.id)).toEqual(f.asset); expect(readFileSync(f.store.assetPath(f.asset.id)).toString()).toBe('user replacement')
    expect(f.store.desktopState()).toEqual(f.state)
  } finally { f.cleanup() }
})

it('cleans staging and retries after decode failure, cancellation and transaction failure without losing the original', async () => {
  const f = await fixture(), paths = readdirSync(join(f.root, 'assets')), original = f.store.assetPath(f.asset.id)
  try {
    await expect(f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, async () => { throw Error('decode failure') }, new AbortController().signal)).rejects.toThrow('decode failure')
    const controller = new AbortController()
    await expect(f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, async id => { const result = await f.probe(id); controller.abort(); return result }, controller.signal)).rejects.toThrow()
    const db = new DatabaseSync(join(f.root, 'too-desktop.sqlite'))
    try {
      db.exec("CREATE TRIGGER fail_upgrade BEFORE UPDATE OF file ON assets BEGIN SELECT RAISE(ABORT,'commit failure'); END;")
      await expect(f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, f.probe, new AbortController().signal)).rejects.toThrow('commit failure')
      db.exec('DROP TRIGGER fail_upgrade')
    } finally { db.close() }
    expect(f.store.builtinMediaUpgraded(f.key)).toBe(false); expect(f.store.assetPath(f.asset.id)).toBe(original)
    expect(readFileSync(original)).toEqual(oldBytes); expect(readdirSync(join(f.root, 'assets'))).toEqual(paths)
    await f.store.upgradeBuiltinMedia(f.key, f.spec.id, f.files, f.probe, new AbortController().signal)
    expect(f.store.builtinMediaUpgraded(f.key)).toBe(true)
  } finally { f.cleanup() }
})

it.each([false, true])('upgrades a catalog ZIP while preserving edited drafts (legacy source identity: %s)', async legacy => {
  const f = await fixture(), mediaId = randomUUID(), bytes = newBytes, preview = Buffer.from('bundle preview')
  const name = 'academy-wipe-v1.zip', path = join(f.root, name)
  const sourceId = legacy ? randomUUID() : f.spec.id
  const spec = { ...f.spec, id: sourceId, assetId: mediaId }, manifest = { format: 'toodesktop-event', version: 2, appVersion: '0.33.2', exportedAt: new Date().toISOString(), source: 'published', spec, media: [{ id: mediaId, name: '学院服.mp4', file: 'media-' + mediaId + '.mp4', preview: 'preview-' + mediaId + '.png', bytes: bytes.length, sha256: hash(bytes), previewBytes: preview.length, previewSha256: hash(preview) }] }
  const zip = new yazl.ZipFile(); zip.addBuffer(Buffer.from(JSON.stringify(manifest)), 'manifest.json'); zip.addBuffer(bytes, manifest.media[0].file); zip.addBuffer(preview, manifest.media[0].preview)
  const done = pipeline(zip.outputStream, createWriteStream(path)); zip.end(); await done
  const entry = { id: f.spec.id, name: f.spec.name, file: name, bytes: readFileSync(path).length, sha256: hash(readFileSync(path)), mediaUpgrade: { version: legacy ? 'wardrobe-superres-20261010-v1' : 'academy-2k-v1', previousSha256: legacy ? [hash('another approved original'), hash(oldBytes)] : hash(oldBytes), ...(legacy ? { sourceId } : {}) } }
  writeFileSync(join(f.root, 'catalog.json'), JSON.stringify({ version: 1, events: [entry] }))
  const service = new EventPackageService(f.store, { open: async () => { throw Error('no picker') }, save: async () => undefined, probe: f.probe }, '0.33.1', () => {})
  const drafts = f.store.drafts(), published = f.store.published()
  try {
    if (legacy) {
      writeFileSync(join(f.root, 'catalog.json'), JSON.stringify({ version: 1, events: [{ ...entry, mediaUpgrade: { ...entry.mediaUpgrade, sourceId: randomUUID() } }] }))
      await expect(ensureBuiltinEvents(f.store, service, f.root)).rejects.toThrow('身份或数量不一致')
      expect(f.store.asset(f.asset.id)).toEqual(f.asset)
      writeFileSync(join(f.root, 'catalog.json'), JSON.stringify({ version: 1, events: [entry] }))
    }
    await ensureBuiltinEvents(f.store, service, f.root); await ensureBuiltinEvents(f.store, service, f.root)
    expect(f.store.drafts()).toEqual(drafts); expect(f.store.published()).toEqual(published); expect(f.store.assets()).toHaveLength(1)
    expect(f.store.asset(f.asset.id).width).toBe(2560); expect(f.store.desktopState()).toEqual(f.state)
  } finally { await service.close(); f.cleanup() }
})
