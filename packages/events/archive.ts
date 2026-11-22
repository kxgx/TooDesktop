import { createReadStream, createWriteStream } from 'node:fs'
import { lstat, mkdir, mkdtemp, rename, rm, stat } from 'node:fs/promises'
import { basename, dirname, extname, join, resolve, sep } from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { Readable, Transform, Writable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import yauzl, { type Entry } from 'yauzl'
import yazl from 'yazl'
import { eventPackageSchema, eventPackageV2Schema, eventSpecSchema, type Asset, type EventDraft, type EventPackageResult, type EventPackageState } from '../contracts/index.ts'
import { videoAssetIds } from './video.ts'
import { repairBuiltinCoordinates } from './builtin-coordinates.ts'
import { AppError, type MediaInfo, type Store } from '../core/store.ts'

const MAX_SMALL = 16 * 1024 ** 2, MAX_MEDIA = 8 * 1024 ** 3
const invalid = (message: string) => new AppError('invalid_event_package', message)
export interface EventPackagePort {
  save(name: string): Promise<string | undefined>
  open(): Promise<string | undefined>
  probe(id: string, kind: Asset['kind']): Promise<MediaInfo>
}

function meter(limit: number, update: (bytes: number) => void = () => {}) {
  let bytes = 0
  const hash = createHash('sha256')
  return {
    stream: new Transform({ transform(chunk: Buffer, _encoding, done) {
      bytes += chunk.length
      if (bytes > limit) return done(invalid('作品包文件超过允许大小'))
      hash.update(chunk); update(bytes); done(null, chunk)
    } }),
    result: () => ({ bytes, sha256: hash.digest('hex') })
  }
}
async function fingerprint(path: string, limit: number, signal: AbortSignal) {
  const check = meter(limit)
  await pipeline(createReadStream(path), check.stream, new Writable({ write(_chunk, _encoding, done) { done() } }), { signal })
  return check.result()
}

async function openArchive(path: string, signal: AbortSignal) {
  const info = await stat(path)
  if (!info.isFile() || info.size > MAX_MEDIA + MAX_SMALL * 33) throw invalid('作品包为空、不是文件或超过 8 GB 素材限制')
  const zip = await new Promise<yauzl.ZipFile>((yes, no) => yauzl.open(path, { lazyEntries: true, autoClose: false, strictFileNames: true, validateEntrySizes: true }, (error, zip) => error ? no(error) : yes(zip)))
  try {
    if (zip.entryCount < 1 || zip.entryCount > 65) throw invalid('这不是 TooDesktop 作品包，或包含未支持的额外文件')
    const entries = await new Promise<Map<string, Entry>>((yes, no) => {
      const entries = new Map<string, Entry>()
      const abort = () => { zip.close(); no(signal.reason) }
      signal.addEventListener('abort', abort, { once: true })
      zip.on('error', no)
      zip.once('end', () => { signal.removeEventListener('abort', abort); yes(entries) })
      zip.on('entry', entry => {
        try {
          signal.throwIfAborted()
          const mode = (entry.externalFileAttributes >>> 16) & 0xf000
          if (entries.size >= 65 || entries.has(entry.fileName) || entry.isEncrypted() || ![0, 8].includes(entry.compressionMethod) || (mode !== 0 && mode !== 0x8000) || (entry.externalFileAttributes & 0x10)) throw invalid('作品包包含重复、加密或非普通文件')
          if (!/^(manifest\.json|preview(-[a-f0-9-]{36})?\.png|media(-[a-f0-9-]{36})?\.(png|jpg|jpeg|webp|mp4|webm|mov|wav|mp3|flac|m4a|aac|ogg))$/.test(entry.fileName)) throw invalid('作品包包含不支持的文件路径')
          if (entry.uncompressedSize > (entry.fileName.startsWith('media') ? MAX_MEDIA : MAX_SMALL)) throw invalid('作品包解压内容超过允许大小')
          entries.set(entry.fileName, entry); zip.readEntry()
        } catch (error) { signal.removeEventListener('abort', abort); no(error) }
      })
      if (signal.aborted) abort(); else zip.readEntry()
    })
    return { zip, entries }
  } catch (error) { zip.close(); throw error }
}
async function entryStream(zip: yauzl.ZipFile, entry: Entry) {
  return new Promise<Readable>((yes, no) => zip.openReadStream(entry, (error, stream) => error ? no(error) : yes(stream)))
}

export class EventPackageService {
  state?: EventPackageState
  private active?: { controller: AbortController; task: Promise<EventPackageResult> }
  private closed = false
  private lastUpdate = 0
  constructor(private store: Store, private port: EventPackagePort, private appVersion: string, private changed: () => void) {}
  probeMedia(id:string,kind:Asset['kind']) { return this.port.probe(id,kind) }
  async prepareBuiltinCatalog<T extends {id:string;name:string}[]>(action:(signal:AbortSignal,progress:(stage:string,done:number,total:number)=>void)=>Promise<T>):Promise<T>{
    let entries:T|undefined
    const result=await this.run('import',async signal=>{if(this.state)this.state.builtin=true;this.update('准备最终视频目录',0);entries=await action(signal,(stage,done,total)=>this.update(stage,total?done/total:0));return{cancelled:false,name:'最终视频目录',source:'published',draftId:entries[0].id}})
    if(result.cancelled||!entries)throw new AppError('cancelled','最终视频准备已取消')
    return entries
  }
  private update(stage: string, progress: number) {
    if (!this.state) return
    const changedStage = this.state.stage !== stage
    this.state = { ...this.state, stage, progress: Math.max(0, Math.min(1, progress)) }
    if (changedStage || Date.now() - this.lastUpdate > 150) { this.lastUpdate = Date.now(); this.changed() }
  }
  private run(operation: 'import' | 'export', action: (signal: AbortSignal) => Promise<EventPackageResult>) {
    if (this.closed) throw new AppError('closing', '应用正在退出')
    if (this.active) throw new AppError('busy', '请等待当前作品包操作完成，或先取消')
    const controller = new AbortController()
    this.state = { operation, stage: '选择文件', progress: 0 }; this.changed()
    const task = Promise.resolve().then(() => action(controller.signal)).catch(error => {
      if (controller.signal.aborted) return { cancelled: true as const }
      throw new AppError(error instanceof AppError ? error.code : 'event_package_failed', `${this.state?.stage || '作品包操作'}失败：${error instanceof Error ? error.message : String(error)}`)
    }).finally(() => { this.active = undefined; this.state = undefined; this.changed() })
    this.active = { controller, task }
    return task
  }
  cancel() { this.active?.controller.abort(new Error('已取消作品包操作')) }
  async close() { this.closed = true; this.cancel(); await this.active?.task.catch(() => {}) }
  export(source: 'draft' | 'published', id: string) {
    return this.run('export', async signal => {
      // Freeze the selected saved version before opening the native file dialog.
      const spec = structuredClone(source === 'published' ? this.store.revision(id).spec : this.store.drafts().find(d => d.spec.id === id)?.spec)
      if (!spec) throw new AppError('event_missing', '作品或草稿不存在，请刷新列表')
      const media = videoAssetIds(spec).map(id=>this.store.asset(id)), version=spec.videoClips?2:1
      const name = (spec.name || '未命名演出').replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').replace(/[. ]+$/, '').slice(0, 100)
      const destination = await this.port.save(`${name}.toodesktop.zip`)
      signal.throwIfAborted()
      if (!destination) return { cancelled: true }
      const partial = join(dirname(destination), `.${basename(destination)}.${randomUUID()}.partial`)
      const zip = new yazl.ZipFile(), output = zip.outputStream as Readable
      zip.on('error', error => output.destroy(error))
      try {
        const packaged: {id:string;name:string;file:string;preview:string;bytes:number;sha256:string;previewBytes:number;previewSha256:string}[] = []
        let totalBytes=0
        for (const item of media) {
          this.update('校验素材', .05)
          const file = this.store.assetPath(item.id), preview = this.store.assetPath(item.id, true)
          const data = await fingerprint(file, MAX_MEDIA, signal), thumb = await fingerprint(preview, MAX_SMALL, signal)
          totalBytes+=data.bytes;if(totalBytes>MAX_MEDIA)throw invalid('作品包媒体总量超过8GB')
          const record = { id:item.id,name:item.name,file:`media${version===2?'-'+item.id:''}${extname(file).toLowerCase()}`,preview:`preview${version===2?'-'+item.id:''}.png`,...data,previewBytes:thumb.bytes,previewSha256:thumb.sha256 }
          packaged.push(record)
          // Media is already compressed. Store it directly and keep memory bounded.
          zip.addFile(file, record.file, { compress: false })
          zip.addFile(preview, record.preview, { compress: false })
        }
        const {preview:_preview,...single}=packaged[0]||{}
        const manifest = (version===1?eventPackageSchema:eventPackageV2Schema).parse({ format: 'toodesktop-event', version, appVersion: this.appVersion, exportedAt: new Date().toISOString(), source, spec, media: version===2?packaged:packaged.length?single:null })
        const json = Buffer.from(JSON.stringify(manifest, null, 2))
        if (json.length > MAX_SMALL) throw invalid('作品编排数据过大')
        zip.addBuffer(json, 'manifest.json')
        this.update('正在导出作品包', .2)
        const progress = meter(MAX_MEDIA + MAX_SMALL * 33, bytes => this.update('正在导出作品包', .2 + .79 * bytes / (packaged.reduce((s,m)=>s+m.bytes+m.previewBytes,0)+json.length+1024)))
        const writing = pipeline(output, progress.stream, createWriteStream(partial, { flags: 'wx' }), { signal })
        zip.end(); await writing; signal.throwIfAborted()
        await rename(partial, destination)
        return { cancelled: false, source, name: spec.name || '未命名演出', draftId: spec.id }
      } finally { output.destroy(); await rm(partial, { force: true }) }
    })
  }
  import() { return this.importPackage() }
  // Main-process bundled catalog only; never exposed as a path-bearing renderer command.
  importBuiltin(path: string, id: string, name: string) { return this.importPackage({ path, id, name }) }
  upgradeBuiltin(path: string, id: string, name: string, upgrade: { key: string; previousSha256: string | string[]; expectedSpecId?: string }) { return this.importPackage({ path, id, name, upgrade }) }
  private importPackage(builtin?: { path: string; id: string; name: string; upgrade?: { key: string; previousSha256: string | string[]; expectedSpecId?: string } }) {
    return this.run('import', async signal => {
      const path = builtin?.path || await this.port.open()
      signal.throwIfAborted()
      if (!path) return { cancelled: true }
      this.update('检查作品包', .02)
      const { zip, entries } = await openArchive(path, signal)
      let temporary: string | undefined
      const root = resolve(this.store.root, 'event-packages')
      try {
        const entry = entries.get('manifest.json')
        if (!entry) throw invalid('压缩包中缺少 TooDesktop 作品清单')
        const chunks: Buffer[] = [], check = meter(MAX_SMALL)
        await pipeline(await entryStream(zip, entry), check.stream, new Writable({ write(chunk, _encoding, done) { chunks.push(Buffer.from(chunk)); done() } }), { signal })
        let raw: unknown
        try { raw = JSON.parse(Buffer.concat(chunks).toString('utf8')) } catch { throw invalid('作品清单损坏，无法读取') }
        if (!raw || typeof raw !== 'object' || !('format' in raw) || raw.format !== 'toodesktop-event') throw invalid('请选择从 TooDesktop 导出的作品 ZIP')
        if (!('version' in raw) || ![1,2].includes(Number(raw.version))) throw invalid('作品包格式版本不受支持，请更新 TooDesktop')
        const parsed = (raw.version===1?eventPackageSchema:eventPackageV2Schema).safeParse(raw)
        if (!parsed.success) throw invalid('作品清单中的编排或素材信息无效')
        const manifest = parsed.data
        const media=Array.isArray(manifest.media)?manifest.media:manifest.media?[{...manifest.media,preview:'preview.png'}]:[]
        const refs=videoAssetIds(manifest.spec)
        if(refs.length!==media.length||media.some(m=>!refs.includes(m.id)))throw invalid('作品包缺少视频片段引用的素材')
        if (manifest.source === 'published' && !eventSpecSchema.safeParse(manifest.spec).success) throw invalid('已发布作品的动作编排无效')
        const expected = ['manifest.json',...media.flatMap(m=>[m.file,m.preview])]
        if (entries.size !== expected.length || expected.some(name => !entries.has(name))) throw invalid('作品包缺少素材，或包含未引用的文件')
        await mkdir(root, { recursive: true })
        if ((await lstat(root)).isSymbolicLink()) throw invalid('作品包临时目录无效')
        temporary = await mkdtemp(join(root, 'import-'))
        for (const item of media) {
          for (const [name, bytes, hash] of [[item.file,item.bytes,item.sha256],[item.preview,item.previewBytes,item.previewSha256]] as const) {
            const entry = entries.get(name)!
            if (entry.uncompressedSize !== bytes) throw invalid('作品包素材长度与清单不一致')
            const check = meter(bytes, count => this.update('解包并校验素材', .1 + .6 * count / bytes))
            await pipeline(await entryStream(zip, entry), check.stream, createWriteStream(join(temporary, name), { flags: 'wx' }), { signal })
            const actual = check.result()
            if (actual.bytes !== bytes || actual.sha256 !== hash) throw invalid('作品包素材校验失败，文件可能已损坏')
          }
        }
        signal.throwIfAborted()
        if (builtin?.upgrade) {
          if (manifest.spec.id !== (builtin.upgrade.expectedSpecId ?? builtin.id) || media.length !== 1) throw invalid('内置媒体升级身份或数量不一致')
          this.update('升级内置媒体', .8)
          const priorHashes = [...new Set(Array.isArray(builtin.upgrade.previousSha256) ? builtin.upgrade.previousSha256 : [builtin.upgrade.previousSha256])]
          await this.store.upgradeBuiltinMedia(builtin.upgrade.key, builtin.id, media.flatMap(m => priorHashes.map(previousSha256 => ({ path: join(temporary!, m.file), previousSha256, sha256: m.sha256 }))), (id, kind) => this.port.probe(id, kind), signal)
          return { cancelled: false, source: 'published', name: builtin.name, draftId: builtin.id }
        }
        const spec: EventDraft = repairBuiltinCoordinates(structuredClone(manifest.spec))
        spec.id = builtin?.id || randomUUID()
        if (builtin) spec.name = builtin.name
        const tracks = new Map(spec.tracks?.map(track => [track.id, randomUUID()]))
        for (const action of spec.actions) if (action.trackId && !tracks.has(action.trackId)) tracks.set(action.trackId, randomUUID())
        spec.tracks = spec.tracks?.map(track => ({ ...track, id: tracks.get(track.id)! }))
        const actionIds=new Map(spec.actions.map(a=>[a.id,randomUUID()]))
        spec.actionLinks=spec.actionLinks?.map(l=>({...l,actionId:actionIds.get(l.actionId)||l.actionId}))
        spec.actions = spec.actions.map(action => ({ ...action, id: actionIds.get(action.id)!, ...(action.trackId ? { trackId: tracks.get(action.trackId)! } : {}) }))
        this.update('导入素材与编排', .8)
        return await this.store.importEventFiles(spec,builtin?'published':manifest.source,media.map(m=>({id:m.id,name:m.name,path:join(temporary!,m.file)})),(id,kind)=>this.port.probe(id,kind),signal,!!builtin)
      } finally {
        zip.close()
        if (temporary) {
          const target = resolve(temporary)
          if (!target.startsWith(root + sep) || dirname(target) !== root) throw invalid('作品包清理路径无效')
          await rm(target, { recursive: true, force: true })
        }
      }
    })
  }
}
