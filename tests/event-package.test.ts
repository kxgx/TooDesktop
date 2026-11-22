import { afterEach, describe, expect, it } from 'vitest'
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve, sep } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { createWriteStream } from 'node:fs'
import { pipeline } from 'node:stream/promises'
import yazl from 'yazl'
import yauzl from 'yauzl'
import { Store } from '../packages/core/store.ts'
import { EventPackageService } from '../packages/events/archive.ts'
import { commandSchema, type EventDraft, type MouseAction } from '../packages/contracts/index.ts'
import { createAction } from '../packages/events/animation.ts'

const roots: string[] = [], stores: Store[] = [], services: EventPackageService[] = []
const metadata = { width: 1280, height: 720, durationMs: 8000, thumbnail: Buffer.from('test preview') }
function setup() {
  const root = mkdtempSync(join(tmpdir(), 'too-event-package-')); roots.push(root)
  const makeStore = (name: string) => { const store = new Store(join(root, name)); stores.push(store); return store }
  const source = makeStore('source'), target = makeStore('target'), archive = join(root, '作品.toodesktop.zip')
  const service = (store: Store, probe = async () => metadata, save = async () => archive) => {
    const result = new EventPackageService(store, { save, open: async () => archive, probe }, '0.24.0', () => {}); services.push(result); return result
  }
  return { root, source, target, archive, service }
}
async function fixture(store: Store, root: string) {
  const file = join(root, '人物视频.webm'); writeFileSync(file, Buffer.alloc(1024 * 1024, 37))
  const asset = await store.importFile(file, async () => metadata)
  const track = randomUUID()
  const mouse: MouseAction = { id: randomUUID(), kind: 'mouse-sequence', atMs: 500, durationMs: 1000, trackId: track, points: [{ ms: 0, x: .4, y: .4, buttons: 0 }, { ms: 100, x: .4, y: .4, buttons: 1 }, { ms: 500, x: .6, y: .5, buttons: 3 }, { ms: 650, x: .6, y: .6, buttons: 2 }, { ms: 900, x: .7, y: .6, buttons: 0 }, { ms: 1000, x: .7, y: .6, buttons: 0 }] }
  const spec: EventDraft = { id: randomUUID(), name: '人物拉动桌面', assetId: asset.id, durationMs: 7000, fit: 'contain', muted: false, actions: [createAction('show-desktop', 0), mouse], tracks: [{ id: track, group: 'mouse', name: '自定义鼠标轨', locked: true }] }
  const published = store.publish(spec)
  return { spec, asset, published }
}
async function contents(file: string) {
  const zip = await new Promise<yauzl.ZipFile>((yes, no) => yauzl.open(file, { lazyEntries: true }, (e, z) => e ? no(e) : yes(z)))
  const data = new Map<string, Buffer>()
  await new Promise<void>((yes, no) => { zip.on('error', no); zip.on('end', yes); zip.on('entry', entry => zip.openReadStream(entry, (error, stream) => {
    if (error) return no(error)
    const chunks: Buffer[] = []; stream.on('error', no); stream.on('data', chunk => chunks.push(chunk)); stream.on('end', () => { data.set(entry.fileName, Buffer.concat(chunks)); zip.readEntry() })
  })); zip.readEntry() })
  return data
}
async function rewrite(file: string, entries: Map<string, Buffer>) {
  const zip = new yazl.ZipFile(), writing = pipeline(zip.outputStream, createWriteStream(file))
  for (const [name, data] of entries) zip.addBuffer(data, name, { compress: false })
  zip.end(); await writing
}
afterEach(async () => {
  for (const service of services.splice(0)) await service.close()
  for (const store of stores.splice(0)) store.close()
  for (const root of roots.splice(0)) { const target = resolve(root); if (!target.startsWith(resolve(tmpdir()) + sep) || !target.includes('too-event-package-')) throw Error('Unexpected cleanup'); rmSync(target, { recursive: true, force: true }) }
})
describe('portable event packages', () => {
  it('round-trips multiple videos and repeated clips with trims, with one copy per asset',async()=>{
    const {root,source,target,archive,service}=setup(),{spec,asset}=await fixture(source,root)
    const second=await source.importFile(join(root,'人物视频.webm'),async()=>metadata)
    const clips=[{id:randomUUID(),assetId:asset.id,atMs:0,inMs:1000,durationMs:2000},{id:randomUUID(),assetId:second.id,atMs:2000,inMs:3000,durationMs:2000},{id:randomUUID(),assetId:asset.id,atMs:5000,inMs:4000,durationMs:2000}]
    const revision=source.publish({...spec,videoClips:clips,videoEditing:{autoJoin:true,tailMs:0,gapFill:'hold'},actionLinks:[{actionId:spec.actions[1].id,clipId:clips[0].id,sourceMs:1500}]})
    await service(source).export('published',revision.revisionId)
    const entries=await contents(archive),manifest=JSON.parse(entries.get('manifest.json')!.toString());expect(manifest.version).toBe(2);expect(entries.size).toBe(5)
    await service(target).import();const imported=target.published()[0].spec
    expect(imported.actionLinks).toEqual([{actionId:imported.actions[1].id,clipId:imported.videoClips![0].id,sourceMs:1500}]);expect(imported.actionLinks![0].clipId).not.toBe(clips[0].id);expect(imported.actionLinks![0].actionId).not.toBe(spec.actions[1].id);expect(imported.videoEditing?.gapFill).toBe('hold')
    expect(target.assets()).toHaveLength(2);expect(imported.videoClips!.map(({id,assetId,...c})=>c)).toEqual(clips.map(({id,assetId,...c})=>c))
    expect(imported.videoClips![0].assetId).toBe(imported.videoClips![2].assetId);expect(imported.videoClips![0].assetId).not.toBe(imported.videoClips![1].assetId);target.validateEvent(imported)
  })
  it('removes all staged media when a later video in a multi-media package fails decoding',async()=>{
    const {root,source,target,service}=setup(),{spec,asset}=await fixture(source,root),second=await source.importFile(join(root,'人物视频.webm'),async()=>metadata)
    const revision=source.publish({...spec,videoClips:[{id:randomUUID(),assetId:asset.id,atMs:0,inMs:0,durationMs:3000},{id:randomUUID(),assetId:second.id,atMs:3000,inMs:0,durationMs:4000}]})
    await service(source).export('published',revision.revisionId);let probes=0
    await expect(service(target,async()=>{if(++probes===2)throw Error('second video decode failed');return metadata}).import()).rejects.toThrow('second video')
    expect(target.assets()).toEqual([]);expect(target.drafts()).toEqual([]);expect(target.published()).toEqual([]);expect(readdirSync(join(target.root,'assets'))).toEqual([])
  })
  it('round-trips an exact published version into a fresh library without source media, then imports again independently', async () => {
    const { root, source, target, archive, service } = setup(), { spec, asset, published } = await fixture(source, root)
    source.saveDraft({ ...spec, name: '未发布的新名字', muted: true })
    const original = source.drafts()
    await service(source).export('published', published.revisionId)
    const zip = await contents(archive)
    expect([...zip.keys()].sort()).toEqual(['manifest.json', 'media.webm', 'preview.png'])
    expect(zip.get('manifest.json')!.toString()).not.toContain(source.root)
    expect(zip.get('media.webm')).toEqual(readFileSync(source.assetPath(asset.id)))
    const importing = service(target), imported = await importing.import()
    expect(imported.cancelled).toBe(false); expect(target.published()).toHaveLength(1)
    const next = target.published()[0].spec
    expect(next.name).toBe(spec.name); expect(next.muted).toBe(false); expect(next.fit).toBe(spec.fit)
    expect(next.id).not.toBe(spec.id); expect(next.assetId).not.toBe(asset.id)
    expect(next.actions.map(({ id, trackId, ...action }) => action)).toEqual(spec.actions.map(({ id, trackId, ...action }) => action))
    expect(next.tracks![0]).toMatchObject({ name: spec.tracks![0].name, locked: true })
    expect(next.actions[1].trackId).toBe(next.tracks![0].id)
    expect(target.asset(next.assetId!).name).toBe('人物视频.webm'); target.validateEvent(next)
    await importing.import(); expect(target.published()).toHaveLength(2); expect(target.assets()).toHaveLength(2)
    expect(source.drafts()).toEqual(original)
    expect(readdirSync(join(target.root, 'event-packages'))).toEqual([])
  })
  it('keeps drafts unpublished, including drafts without video or valid execution timing', async () => {
    const { source, target, service } = setup()
    const spec: EventDraft = { id: randomUUID(), name: '', assetId: null, durationMs: 500, actions: [{ ...createAction('show-desktop', 800), trackId: 'legacy-window' }, { ...createAction('restore-windows', 900), trackId: 'legacy-window' }], fit: 'cover', muted: true }
    source.saveDraft(spec); await service(source).export('draft', spec.id); await service(target).import()
    expect(target.drafts()[0].spec.actions[0].atMs).toBe(800); expect(target.published()).toEqual([]); expect(target.assets()).toEqual([])
    expect(target.drafts()[0].spec.actions[0].trackId).toBe(target.drafts()[0].spec.actions[1].trackId)
    expect(target.drafts()[0].spec.actions[0].trackId).not.toBe('legacy-window')
  })
  it.each(['hash', 'missing', 'version', 'path', 'duplicate', 'huge'])('rejects %s corruption without modifying existing data', async kind => {
    const { root, source, target, archive, service } = setup(), { published } = await fixture(source, root)
    await service(source).export('published', published.revisionId)
    const entries = await contents(archive)
    if (kind === 'hash') entries.set('media.webm', Buffer.alloc(entries.get('media.webm')!.length, 1))
    if (kind === 'missing') entries.delete('media.webm')
    if (kind === 'version') { const json = JSON.parse(entries.get('manifest.json')!.toString()); json.version = 99; entries.set('manifest.json', Buffer.from(JSON.stringify(json))) }
    await rewrite(archive, entries)
    if (kind === 'duplicate') {
      const zip = new yazl.ZipFile(), writing = pipeline(zip.outputStream, createWriteStream(archive))
      zip.addBuffer(entries.get('manifest.json')!, 'manifest.json'); zip.addBuffer(entries.get('media.webm')!, 'media.webm'); zip.addBuffer(entries.get('media.webm')!, 'media.webm'); zip.end(); await writing
    }
    if (['path', 'huge'].includes(kind)) {
      const data = readFileSync(archive)
      if (kind === 'path') { const from = Buffer.from('manifest.json'), to = Buffer.from('../ghost.json'); for (let pos = data.indexOf(from); pos >= 0; pos = data.indexOf(from, pos + to.length)) to.copy(data, pos) }
      if (kind === 'huge') for (let i = 0; i < data.length - 46; i++) if (data.readUInt32LE(i) === 0x02014b50 && data.subarray(i + 46, i + 59).toString() === 'manifest.json') data.writeUInt32LE(32 * 1024 ** 2, i + 24)
      writeFileSync(archive, data)
    }
    const keep: EventDraft = { id: randomUUID(), name: '保留作品', assetId: null, durationMs: 8000, actions: [], fit: 'cover', muted: true }; target.saveDraft(keep)
    await expect(service(target).import()).rejects.toThrow()
    expect(target.drafts().map(d => d.spec)).toEqual([keep]); expect(target.assets()).toEqual([]); expect(readdirSync(join(target.root, 'assets'))).toEqual([])
  })
  it('rolls back media, draft and publication together when decoded duration is incompatible', async () => {
    const { root, source, target, service } = setup(), { published } = await fixture(source, root)
    await service(source).export('published', published.revisionId)
    await expect(service(target, async () => ({ ...metadata, durationMs: 1000 })).import()).rejects.toThrow('演出时长')
    expect(target.drafts()).toEqual([]); expect(target.published()).toEqual([]); expect(target.assets()).toEqual([]); expect(readdirSync(join(target.root, 'assets'))).toEqual([])
  })
  it('cancels during probing, drains on shutdown, and refuses overlapping operations', async () => {
    const { root, source, target, service } = setup(), { published } = await fixture(source, root)
    await service(source).export('published', published.revisionId)
    let release!: () => void, entered!: () => void
    const started = new Promise<void>(yes => { entered = yes }), gate = new Promise<void>(yes => { release = yes })
    const importing = service(target, async () => { entered(); await gate; return metadata })
    const task = importing.import(); await started
    expect(() => importing.import()).toThrow('等待'); const closing = importing.close(); release()
    expect(await task).toEqual({ cancelled: true }); await closing
    expect(target.drafts()).toEqual([]); expect(target.assets()).toEqual([]); expect(readdirSync(join(target.root, 'assets'))).toEqual([])
  })
  it('does not accept renderer paths or export a missing asset as a complete package', async () => {
    expect(commandSchema.safeParse({ type: 'event.package.import', path: 'C:/private' }).success).toBe(false)
    expect(commandSchema.safeParse({ type: 'event.package.export', source: 'draft', id: randomUUID(), path: 'C:/private' }).success).toBe(false)
    const { source, service } = setup(); await expect(service(source).export('draft', randomUUID())).rejects.toThrow('不存在')
  })
})

it('round-trips force-field tracks and all force settings in a published ZIP',async()=>{
 const {root,source,target,service}=setup(),{spec}=await fixture(source,root),track=randomUUID()
 const field={...createAction('force-field',100),trackId:track},published=source.publish({...spec,actions:[field],tracks:[{id:track,group:'field',name:'推力',locked:false}]})
 await service(source).export('published',published.revisionId)
 const result=await service(target).import();expect(result.cancelled).toBe(false)
 if(result.cancelled)return
 const imported=target.drafts().find(d=>d.spec.id===result.draftId)!.spec
 expect(imported.actions[0]).toMatchObject({...field,id:expect.any(String),trackId:expect.any(String)})
 expect(imported.actions[0].id).not.toBe(field.id);expect(imported.tracks?.[0].group).toBe('field')
})
