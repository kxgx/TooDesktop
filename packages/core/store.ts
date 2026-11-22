import { characterOutfits, outfitForItem } from './character-catalog.ts'
import type {FinalBuiltinCatalog,FinalCatalogInfo,StagedBuiltinAsset} from './builtin-content.ts'
import {isDefaultSkinLabelUpdate,isDefaultSkinMediaUpdate} from './builtin-content.ts'
import { DatabaseSync } from 'node:sqlite'
import { videoAssetIds, videoClips } from '../events/video.ts'
import { createHash, randomUUID } from 'node:crypto'
import { isDeepStrictEqual } from 'node:util'
import { desktopStateSchema, type DesktopState } from '../contracts/index.ts'
import { createReadStream, mkdirSync, existsSync } from 'node:fs'
import { copyFile, rename, rm, stat, writeFile } from 'node:fs/promises'
import { join, extname, basename } from 'node:path'
import { defaultSettings, draftSchema, eventSpecSchema, generationJobSchema, generationProjectSchema, settingsSchema, type Asset, type DraftRecord, type EventDraft, type GenerationJob, type GenerationProject, type GenerationProjectRecord, type PublishedEvent, type Settings } from '../contracts/index.ts'
export type MediaInfo = { width: number; height: number; durationMs: number | null; thumbnail: Buffer }
export class AppError extends Error { constructor(public code: string, message: string) { super(message) } }
const supported: Record<string, Asset['kind']> = { '.png': 'image', '.jpg': 'image', '.jpeg': 'image', '.webp': 'image', '.mp4': 'video', '.webm': 'video', '.mov': 'video', '.wav': 'audio', '.mp3': 'audio', '.flac': 'audio', '.m4a': 'audio', '.aac': 'audio', '.ogg': 'audio' }
async function mediaHash(path: string) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  return hash.digest('hex')
}
export class Store {
  private db: DatabaseSync
  private pending = new Map<string, string>()
  constructor(public root: string) {
    mkdirSync(join(root, 'assets'), { recursive: true })
    this.db = new DatabaseSync(join(root, 'too-desktop.sqlite'))
    this.db.exec(`PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
      CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS assets(id TEXT PRIMARY KEY, file TEXT NOT NULL, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS revisions(id TEXT PRIMARY KEY, event_id TEXT NOT NULL, revision INTEGER NOT NULL, data TEXT NOT NULL, published_at TEXT NOT NULL, UNIQUE(event_id,revision));
      CREATE TABLE IF NOT EXISTS generation_projects(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS generation_jobs(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);`)
    const version = this.db.prepare("SELECT value FROM meta WHERE key='schema'").get() as { value: string } | undefined
    if (version && !['1', '2', '3', '4', '5', '6', '7'].includes(version.value)) throw new AppError('database_version', '数据版本比当前应用新，请使用新版应用打开')
    if (version && version.value !== '7') {
      const backup = join(root, 'too-desktop.before-schema7.sqlite')
      if (!existsSync(backup)) this.db.prepare('VACUUM INTO ?').run(backup)
    }
    this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('schema','7')").run()
  }
  close() { this.db.close() }
  settings(): Settings {
    const row = this.db.prepare("SELECT value FROM meta WHERE key='settings'").get() as { value: string } | undefined
    return row ? settingsSchema.parse(JSON.parse(row.value)) : structuredClone(defaultSettings)
  }
  saveSettings(settings: Settings) {
    const parsed = settingsSchema.parse(settings)
    for (const id of [...parsed.rotationIds, ...parsed.wallpaperAssignments.map(item => item.assetId), ...(parsed.wallpaperId ? [parsed.wallpaperId] : [])]) this.asset(id)
    this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('settings',?)").run(JSON.stringify(parsed))
  }
  desktopState(): DesktopState {
    const row = this.db.prepare("SELECT value FROM meta WHERE key='desktop-playback:v1'").get() as { value: string } | undefined
    if (row) { const raw = JSON.parse(row.value); delete raw.interactionWidget?.idleAssetIds /* from a removed test feature */; const state = desktopStateSchema.parse(raw); state.profiles.wallpaper.settings = this.settings(); return state }
    const settings = this.settings(), ordinaryId = randomUUID(), characterId = randomUUID()
    const builtins = characterOutfits.flatMap(o=>[...o.eventIds])
    const events = builtins.flatMap(id => { const r = this.published().find(r=>r.spec.id===id); return r ? [r] : [] })
    const assetIds = [...new Set(events.flatMap(r=>videoAssetIds(r.spec)))]
    const playlist = (id: string, name: string) => ({ id, name, items: [] as DesktopState['profiles']['wallpaper']['playlists'][number]['items'], order: 'sequence' as const, intervalSeconds: 300, timing: 'duration' as const })
    return { version: 1, catalogVersion: 0, interactionWidget:{enabled:true,position:null}, selectedOutfitId: 'shirt-v1', favoriteOutfitIds: [], customOutfits: [], outfitAssignments: [], activeMode: settings.wallpaperId || settings.wallpaperAssignments.length ? 'wallpaper' : null, characterAssetIds: assetIds, profiles: {
      wallpaper: { settings, current: settings.wallpaperId ? {kind:'asset',id:settings.wallpaperId} : null, autoPlay: settings.rotationMinutes > 0, selectedPlaylistId: ordinaryId, playlists: [{ ...playlist(ordinaryId,'我的壁纸'), items: settings.rotationIds.map(id=>({kind:'asset' as const,id})), intervalSeconds: Math.max(5,settings.rotationMinutes*60 || 300), timing:'interval' }] },
      tuling: { settings: { ...defaultSettings }, current: null, autoPlay: false, selectedPlaylistId: characterId, playlists: [{...playlist(characterId,'衬衣 · 日常'),items:assetIds.slice(0,1).map(id=>({kind:'asset' as const,id}))}] }
    } }
  }
  saveDesktopState(input: DesktopState) {
    const state = desktopStateSchema.parse(input)
    if (state.profiles.wallpaper.playlists.some(p=>p.items.some(i=>i.kind==='event'))) throw new AppError('invalid_playlist','普通壁纸列表不能包含互动演出')
    this.db.exec('BEGIN IMMEDIATE')
    try { this.saveSettings(state.profiles.wallpaper.settings); this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('desktop-playback:v1',?)").run(JSON.stringify(state)); this.db.exec('COMMIT') }
    catch(error) { this.db.exec('ROLLBACK'); throw error }
  }
  private retiredContent():{assets:string[];events:string[];drafts:string[]}{const row=this.db.prepare("SELECT value FROM meta WHERE key='retired-content:v1'").get() as {value:string}|undefined;return row?JSON.parse(row.value):{assets:[],events:[],drafts:[]}}
  assets(includeRetired=false): Asset[] { const retired=new Set(includeRetired?[]:this.retiredContent().assets);return (this.db.prepare('SELECT data FROM assets ORDER BY rowid DESC').all() as { data: string }[]).map(r => JSON.parse(r.data) as Asset).filter(a=>!retired.has(a.id)) }
  asset(id: string): Asset {
    const row = this.db.prepare('SELECT data FROM assets WHERE id=?').get(id) as { data: string } | undefined
    if (!row || !existsSync(this.assetPath(id))) throw new AppError('asset_missing', '素材文件不存在，请重新导入')
    return JSON.parse(row.data)
  }
  /** Where an asset is used, in words for the delete confirmation. */
  assetUsage(id: string) {
    const name = (spec: EventDraft) => spec.name || '未命名演出'
    const events = [...new Set(this.published().filter(r => videoAssetIds(r.spec).includes(id)).map(r => name(r.spec)))]
    const drafts = [...new Set(this.drafts().filter(r => videoAssetIds(r.spec).includes(id)).map(r => name(r.spec)))]
    const s = this.desktopState(), has = (mode: 'wallpaper' | 'tuling') => s.profiles[mode].playlists.some(p => p.items.some(i => i.kind === 'asset' && i.id === id)) || s.profiles[mode].current?.id === id
    const playing = s.activeMode ? s.profiles[s.activeMode].current?.kind === 'asset' && s.profiles[s.activeMode].current?.id === id || s.profiles[s.activeMode].settings.wallpaperId === id : false
    return { events, drafts, wallpaper: has('wallpaper'), tuling: has('tuling') || s.characterAssetIds.includes(id), playing }
  }
  /**
   * Delete one of the user's own assets (imported or AI result) everywhere: playlists, 图零零's day, outfit
   * assignments, then the file. Built-in content stays; an asset in a desktop event or on screen right now is
   * refused with what to do instead (Windows keeps a playing file locked).
   */
  async deleteAsset(id: string) {
    const asset = this.asset(id)
    if (asset.source === 'sample') throw new AppError('builtin_asset', '内置内容不能删除')
    const usage = this.assetUsage(id)
    const event = usage.events[0] ?? usage.drafts[0]
    if (event) throw new AppError('asset_in_use', `这个视频正用在演出“${event}”里，请先在演出工作室换掉视频或删除那场演出`)
    if (usage.playing) throw new AppError('asset_in_use', '这个视频正在桌面上播放，先换一个再删除')
    const state = structuredClone(this.desktopState())
    for (const profile of Object.values(state.profiles)) {
      for (const list of profile.playlists) list.items = list.items.filter(i => !(i.kind === 'asset' && i.id === id))
      if (profile.current?.kind === 'asset' && profile.current.id === id) profile.current = null
      const st = profile.settings
      if (st.wallpaperId === id) st.wallpaperId = null
      st.rotationIds = st.rotationIds.filter(x => x !== id)
      st.wallpaperAssignments = st.wallpaperAssignments.filter(a => a.assetId !== id)
    }
    state.characterAssetIds = state.characterAssetIds.filter(x => x !== id)
    state.outfitAssignments = state.outfitAssignments.filter(a => !(a.item.kind === 'asset' && a.item.id === id))
    const file = this.assetPath(id), thumbnail = this.assetPath(id, true)
    this.saveDesktopState(state)
    this.db.prepare('DELETE FROM assets WHERE id=?').run(id)
    await Promise.allSettled([rm(file, { force: true }), rm(thumbnail, { force: true })])
  }
  assetPath(id: string, thumbnail = false): string {
    if (!/^[a-f0-9-]{36}$/i.test(id)) throw new AppError('asset_missing', '无效素材 ID')
    const temporary = this.pending.get(id)
    if (temporary) return thumbnail ? temporary.replace(/\.[^.]+$/, '.thumb.png') : temporary
    const row = this.db.prepare('SELECT file FROM assets WHERE id=?').get(id) as { file: string } | undefined
    if (!row && thumbnail) return join(this.root, 'assets', `${id}.thumb.png`)
    if (!row || basename(row.file) !== row.file) throw new AppError('asset_missing', '素材不存在')
    return join(this.root, 'assets', thumbnail ? row.file.replace(/\.[^.]+$/, '.thumb.png') : row.file)
  }
  async importFile(path: string, probe: (id: string, kind: Asset['kind']) => Promise<MediaInfo>, source: Asset['source'] = 'import', derived?: { name: string; derivation: NonNullable<Asset['derivation']> }, signal?: AbortSignal, commit?: (asset: Asset, file: string) => void): Promise<Asset> {
    const ext = extname(path).toLowerCase(), kind = supported[ext]
    if (!kind) throw new AppError('unsupported_media', '支持 PNG、JPG、WebP、MP4、WebM、MOV、WAV、MP3、FLAC、M4A、AAC 和 OGG 素材')
    const info = await stat(path)
    if (!info.isFile() || info.size === 0 || info.size > 8 * 1024 ** 3) throw new AppError('invalid_media', '素材为空或超过 8 GB')
    const id = randomUUID(), file = `${id}${ext}`, destination = join(this.root, 'assets', file), temporary = `${destination}.partial`
    try {
      await copyFile(path, temporary)
      await rename(temporary, destination)
      this.pending.set(id, destination)
      const metadata = await probe(id, kind)
      signal?.throwIfAborted()
      if (!Number.isFinite(metadata.width) || !Number.isFinite(metadata.height) || (kind !== 'audio' && (metadata.width < 1 || metadata.height < 1)) || (kind !== 'image' && (!metadata.durationMs || !Number.isFinite(metadata.durationMs)))) throw new AppError('invalid_media', '无法读取媒体尺寸或时长')
      await writeFile(this.assetPath(id, true), metadata.thumbnail)
      signal?.throwIfAborted()
      const asset: Asset = { id, name: derived?.name || basename(path), kind, bytes: info.size, width: metadata.width, height: metadata.height, durationMs: metadata.durationMs, createdAt: new Date().toISOString(), url: `too-asset://media/${id}`, thumbnail: `too-asset://media/${id}/thumb`, source, ...(derived ? { derivation: derived.derivation } : {}) }
      if (commit) commit(asset, file)
      else this.db.prepare('INSERT INTO assets VALUES (?,?,?)').run(id, file, JSON.stringify(asset))
      return asset
    } catch (error) {
      await Promise.allSettled([rm(temporary, { force: true }), rm(destination, { force: true }), rm(this.assetPath(id, true), { force: true })])
      throw error
    } finally { this.pending.delete(id) }
  }
  drafts(includeRetired=false): DraftRecord[] { const retired=new Set(includeRetired?[]:this.retiredContent().drafts);return (this.db.prepare('SELECT data,updated_at FROM drafts ORDER BY updated_at DESC').all() as { data: string; updated_at: string }[]).map(r => ({ spec: draftSchema.parse(JSON.parse(r.data)), updatedAt: r.updated_at })).filter(d=>!retired.has(d.spec.id)) }
  saveDraft(spec: EventDraft) {
    const parsed = draftSchema.parse(spec)
    if (parsed.assetId) this.asset(parsed.assetId)
    for (const id of videoAssetIds(parsed)) this.asset(id)
    this.db.prepare('INSERT OR REPLACE INTO drafts VALUES (?,?,?)').run(parsed.id, JSON.stringify(parsed), new Date().toISOString())
  }
  deleteDraft(id: string) { this.db.prepare('DELETE FROM drafts WHERE id=?').run(id) }
  // One database boundary for a newly imported event and its already-probed media.
  // importFile owns file cleanup if this transaction fails.
  importEvent(spec: EventDraft, source: 'draft' | 'published', media?: { asset: Asset; file: string } | { asset: Asset; file: string }[], builtin = false) {
    this.db.exec('BEGIN IMMEDIATE')
    try {
      if (this.drafts().some(d => d.spec.id === spec.id)) throw new AppError('event_exists', '导入作品 ID 已存在')
      for(const item of media?Array.isArray(media)?media:[media]:[])this.db.prepare('INSERT INTO assets VALUES (?,?,?)').run(item.asset.id,item.file,JSON.stringify(item.asset))
      const parsed = source === 'published' ? this.validateEvent(spec) : draftSchema.parse(spec)
      this.saveDraft(parsed)
      const revisionId = source === 'published' ? randomUUID() : undefined
      if (revisionId) this.db.prepare('INSERT INTO revisions VALUES (?,?,?,?,?)').run(revisionId, parsed.id, 1, JSON.stringify(parsed), new Date().toISOString())
      if (builtin) this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-event:' + parsed.id, 'installed')
      this.db.exec('COMMIT')
      return { cancelled: false as const, source, name: parsed.name || '未命名演出', draftId: parsed.id, revisionId }
    } catch (error) { this.db.exec('ROLLBACK'); throw error }
  }
  async importEventFiles(spec:EventDraft,source:'draft'|'published',files:{id:string;name:string;path:string}[],probe:(id:string,kind:Asset['kind'])=>Promise<MediaInfo>,signal:AbortSignal,builtin=false){
    const staged:{asset:Asset;file:string}[]=[],ids=new Map<string,string>()
    try{
      for(const media of files){signal.throwIfAborted();await this.importFile(media.path,probe,builtin?'sample':'import',undefined,signal,(asset,file)=>{asset.name=media.name;staged.push({asset,file});ids.set(media.id,asset.id)})}
      signal.throwIfAborted()
      const clipIds=new Map(spec.videoClips?.map(c=>[c.id,randomUUID()]))
      const next={...spec,actionLinks:spec.actionLinks?.map(l=>({...l,clipId:clipIds.get(l.clipId)||l.clipId})),assetId:spec.assetId?ids.get(spec.assetId)||null:null,...(spec.videoClips?{videoClips:spec.videoClips.map(c=>({...c,id:clipIds.get(c.id)!,assetId:ids.get(c.assetId)!}))}:{})}
      if(next.videoClips)next.assetId=videoClips(next)[0]?.assetId||null
      return this.importEvent(next,source,staged,builtin)
    }catch(error){await Promise.allSettled(staged.flatMap(({asset,file})=>[rm(join(this.root,'assets',file),{force:true}),rm(this.assetPath(asset.id,true),{force:true})]));throw error}
  }
  builtinInstalled(id: string) { return !!this.db.prepare('SELECT value FROM meta WHERE key=?').get('builtin-event:' + id) }
  builtinMediaUpgraded(key: string) { return !!this.db.prepare('SELECT value FROM meta WHERE key=?').get('builtin-media:' + key) }
  finalCatalogInfo():FinalCatalogInfo|undefined {const row=this.db.prepare("SELECT value FROM meta WHERE key='builtin-final-current'").get() as {value:string}|undefined;return row?JSON.parse(row.value):undefined}
  repairDefaultSkinChoreography(repairs:{mediaId:string;sha256:string;before:EventDraft;previous?:EventDraft;after:EventDraft}[]){
    const key='builtin-choreography:default-skin-r618-v2'
    if(this.db.prepare('SELECT value FROM meta WHERE key=?').get(key))return
    const catalog=this.finalCatalogInfo();if(!catalog)return
    const updates:{table:'drafts'|'revisions';id:string;before:string;after:string}[]=[]
    for(const repair of repairs){
      const media=catalog.media.find(m=>m.id===repair.mediaId&&m.outfitId==='original-4k-v1'&&(m.sha256===repair.sha256||m.sourceSha256===repair.sha256))
      if(!media||!catalog.eventIds.includes(repair.before.id)||repair.before.id!==repair.after.id)continue
      const local=(spec:EventDraft)=>draftSchema.parse({...spec,assetId:media.assetId,videoClips:spec.videoClips?.map(c=>({...c,assetId:media.assetId}))})
      const baseline=local(repair.before),after=this.validateEvent(local(repair.after))
      for(const table of ['drafts','revisions'] as const){
        // Historical revisions stay intact; only the currently published original
        // and an unchanged draft are eligible. User names are retained separately.
        const row=(table==='drafts'?this.db.prepare('SELECT id,data FROM drafts WHERE id=?'):this.db.prepare('SELECT id,data FROM revisions WHERE event_id=? ORDER BY revision DESC LIMIT 1')).get(baseline.id) as {id:string;data:string}|undefined
        if(!row)continue
        const spec=draftSchema.parse(JSON.parse(row.data))
        if(![baseline,...(repair.previous?[local(repair.previous)]:[])].some(expected=>isDeepStrictEqual({...spec,name:''},{...expected,name:''})))continue
        updates.push({table,id:row.id,before:row.data,after:JSON.stringify({...after,name:spec.name})})
      }
    }
    if(!updates.length)return
    this.db.exec('BEGIN IMMEDIATE')
    try{
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run(key,JSON.stringify({at:new Date().toISOString(),updates}))
      for(const row of updates)this.db.prepare(`UPDATE ${row.table} SET data=? WHERE id=?`).run(row.after,row.id)
      this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  refreshDefaultSkinCatalog(catalog:FinalBuiltinCatalog,sha256:string,staged:StagedBuiltinAsset[]){
    const prior=this.finalCatalogInfo()
    if(!prior||!isDefaultSkinMediaUpdate(catalog,prior))throw new AppError('catalog_changed','默认皮肤更新不能修改其他装扮或身份')
    const changed=catalog.media.filter(m=>prior.media.find(old=>old.id===m.id)!.sha256!==m.sha256)
    if(changed.length!==staged.length||changed.some(m=>!staged.some(s=>s.media.id===m.id&&s.media.sha256===m.sha256)))throw new AppError('catalog_changed','默认皮肤更新素材不完整')
    const before=changed.map(m=>{const old=prior.media.find(old=>old.id===m.id)!;return {asset:this.asset(old.assetId),file:basename(this.assetPath(old.assetId))}})
    if(before.some(a=>a.asset.source!=='sample'))throw new AppError('catalog_changed','用户导入的素材不能自动替换')
    const info:FinalCatalogInfo={...prior,release:catalog.release,sha256,media:catalog.media.map(m=>({...m,assetId:prior.media.find(old=>old.id===m.id)!.assetId}))}
    this.db.exec('BEGIN IMMEDIATE')
    try{
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-final-recovery:'+catalog.release,JSON.stringify({at:new Date().toISOString(),mediaRefresh:true,previousCatalog:prior,assets:before,before:this.desktopState()}))
      for(const s of staged){const old=before.find(a=>a.asset.id===prior.media.find(m=>m.id===s.media.id)!.assetId)!.asset;const next={...old,bytes:s.asset.bytes,width:s.asset.width,height:s.asset.height,durationMs:s.asset.durationMs,url:`too-asset://media/${old.id}?v=${s.media.sha256}`,thumbnail:`too-asset://media/${old.id}/thumb?v=${s.media.sha256}`};this.db.prepare('UPDATE assets SET file=?,data=? WHERE id=?').run(s.file,JSON.stringify(next),old.id)}
      this.db.prepare("UPDATE meta SET value=? WHERE key='builtin-final-current'").run(JSON.stringify(info))
      this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  renameDefaultSkinCatalog(catalog:FinalBuiltinCatalog,sha256:string){
    const prior=this.finalCatalogInfo();if(!prior||!isDefaultSkinLabelUpdate(catalog,prior))throw new AppError('catalog_changed','皮肤名称更新不允许修改素材')
    const changed=catalog.media.filter(m=>prior.media.find(old=>old.id===m.id)!.name!==m.name),assets=this.assets(true),drafts=this.drafts(true),revisions=this.published(true),state=this.desktopState()
    const info={...prior,sha256,media:prior.media.map(old=>({...old,name:catalog.media.find(m=>m.id===old.id)!.name}))}
    this.db.exec('BEGIN IMMEDIATE')
    try{
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-final-labels:'+sha256,JSON.stringify({at:new Date().toISOString(),previousCatalog:prior,assets:assets.filter(a=>changed.some(m=>prior.media.find(old=>old.id===m.id)!.assetId===a.id)),drafts:drafts.filter(d=>catalog.events.some(e=>e.id===d.spec.id&&changed.some(m=>m.id===e.mediaId))),revisions:revisions.filter(r=>catalog.events.some(e=>e.id===r.spec.id&&changed.some(m=>m.id===e.mediaId))),before:state}))
      for(const m of changed){
        const old=prior.media.find(old=>old.id===m.id)!,asset=assets.find(a=>a.id===old.assetId)
        if(asset?.name===old.name)this.db.prepare('UPDATE assets SET data=? WHERE id=?').run(JSON.stringify({...asset,name:m.name}),asset.id)
        const event=catalog.events.find(e=>e.mediaId===m.id);if(!event)continue
        for(const d of drafts.filter(d=>d.spec.id===event.id&&d.spec.name===old.name))this.db.prepare('UPDATE drafts SET data=? WHERE id=?').run(JSON.stringify({...d.spec,name:m.name}),d.spec.id)
        for(const r of revisions.filter(r=>r.spec.id===event.id&&r.spec.name===old.name))this.db.prepare('UPDATE revisions SET data=? WHERE id=?').run(JSON.stringify({...r.spec,name:m.name}),r.revisionId)
      }
      this.db.prepare("UPDATE meta SET value=? WHERE key='builtin-final-current'").run(JSON.stringify(info))
      this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  // A new complete outfit supplements the current catalog. Existing asset IDs,
  // edited scripts, queues, clocks, screen settings and favorites remain exact.
  appendFinalCatalog(catalog:FinalBuiltinCatalog,sha256:string,staged:StagedBuiltinAsset[]){
    const prior=this.finalCatalogInfo()
    if(!prior||prior.release===catalog.release||!prior.media.every(old=>{const next=catalog.media.find(m=>m.id===old.id);return !!next&&Object.entries(next).every(([key,value])=>old[key as keyof typeof old]===value)})||!prior.eventIds.every(id=>catalog.events.some(e=>e.id===id)))throw new AppError('catalog_changed','新增装扮不能修改已有最终素材')
    const incoming=catalog.media.filter(m=>!prior.media.some(old=>old.id===m.id)),events=catalog.events.filter(e=>!prior.eventIds.includes(e.id))
    if(!incoming.length||incoming.length!==staged.length||incoming.some(m=>!staged.some(s=>s.media.id===m.id))||incoming.some(m=>prior.media.some(old=>old.outfitId===m.outfitId)))throw new AppError('catalog_changed','新增装扮素材不完整')
    if(events.some(e=>this.drafts(true).some(d=>d.spec.id===e.id)||this.published(true).some(r=>r.spec.id===e.id)))throw new AppError('event_exists','新增演出与已有作品冲突')
    const before=this.desktopState(),state=structuredClone(before),local=new Map(staged.map(s=>[s.media.id,s.asset.id]))
    state.characterAssetIds=[...new Set([...state.characterAssetIds,...staged.filter(s=>['idle','tablet','office'].includes(s.media.kind)).map(s=>s.asset.id)])]
    for(const s of staged)state.outfitAssignments.push({item:{kind:'asset',id:s.asset.id},outfitId:['idle','tablet','office'].includes(s.media.kind)?s.media.outfitId:null})
    for(const e of events)state.outfitAssignments.push({item:{kind:'event',id:e.id},outfitId:staged.find(s=>s.media.id===e.mediaId)!.media.outfitId})
    const info:FinalCatalogInfo={release:catalog.release,sha256,media:[...prior.media,...staged.map(s=>({...s.media,assetId:s.asset.id}))],eventIds:[...prior.eventIds,...events.map(e=>e.id)]}
    this.db.exec('BEGIN IMMEDIATE')
    try{
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-final-recovery:'+catalog.release,JSON.stringify({at:new Date().toISOString(),additive:true,before,previousCatalog:prior}))
      for(const s of staged)this.db.prepare('INSERT INTO assets VALUES (?,?,?)').run(s.asset.id,s.file,JSON.stringify(s.asset))
      for(const e of events){const spec=structuredClone(e.spec);spec.name=e.name;spec.assetId=local.get(e.mediaId)!;spec.videoClips=spec.videoClips!.map(c=>({...c,assetId:local.get(c.assetId)!}));const parsed=this.validateEvent(spec);this.saveDraft(parsed);this.db.prepare('INSERT INTO revisions VALUES (?,?,?,?,?)').run(randomUUID(),e.id,1,JSON.stringify(parsed),new Date().toISOString());this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-event:'+e.id,'installed')}
      this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('desktop-playback:v1',?)").run(JSON.stringify(desktopStateSchema.parse(state)))
      this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('builtin-final-current',?)").run(JSON.stringify(info))
      this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  // Media has already passed hash checks and real decoding. Commit the complete
  // replacement once; old files/records remain recoverable for generation history.
  installFinalCatalog(catalog:FinalBuiltinCatalog,sha256:string,staged:StagedBuiltinAsset[]){
    const prior=this.finalCatalogInfo();if(prior?.release===catalog.release)throw new AppError('catalog_exists','最终素材目录已经安装')
    const before=this.desktopState(),oldAssets=this.assets(true),oldDrafts=this.drafts(true),oldRevisions=this.published(true),activeAssets=this.assets(),activeDrafts=this.drafts(),activeRevisions=this.published()
    const requestRow=this.db.prepare("SELECT value FROM meta WHERE key='replace-final-content-request:v1'").get() as {value:string}|undefined
    const request=requestRow?JSON.parse(requestRow.value) as {release:string;assetIds:string[];draftIds:string[];revisionIds:string[]}:undefined,replaceAll=request?.release===catalog.release
    const equalIds=(a:string[],b:string[])=>JSON.stringify([...a].sort())===JSON.stringify([...b].sort())
    if(replaceAll&&(!equalIds(request!.assetIds,activeAssets.map(a=>a.id))||!equalIds(request!.draftIds,activeDrafts.map(d=>d.spec.id))||!equalIds(request!.revisionIds,activeRevisions.map(r=>r.revisionId))))throw new AppError('catalog_changed','待替换的旧内容已变化，请重新核对恢复备份')
    const owned=new Set((this.db.prepare("SELECT key FROM meta WHERE key LIKE 'builtin-event:%'").all() as {key:string}[]).map(r=>r.key.slice('builtin-event:'.length)))
    for(const id of prior?.eventIds||[])owned.add(id)
    for(const e of catalog.events)if(oldRevisions.some(r=>r.spec.id===e.id)&&!owned.has(e.id)&&!replaceAll)throw new AppError('event_exists','最终演出ID与自有作品冲突')
    const retired=this.retiredContent(),retiredAssets=new Set([...retired.assets,...activeAssets.filter(a=>replaceAll||a.source==='sample').map(a=>a.id)]),retiredEvents=new Set([...retired.events,...activeRevisions.filter(r=>replaceAll||owned.has(r.spec.id)).map(r=>r.spec.id)]),retiredDrafts=new Set([...retired.drafts,...activeDrafts.filter(d=>replaceAll||owned.has(d.spec.id)).map(d=>d.spec.id)])
    const daily=staged.filter(s=>['idle','tablet','office'].includes(s.media.kind)),local=new Map(staged.map(s=>[s.media.id,s.asset.id])),dailyFor=(outfitId:string)=>daily.filter(s=>s.media.outfitId===outfitId).map(s=>s.asset.id)
    const owner=(id:string)=>outfitForItem(before,{kind:'asset',id},oldRevisions),firstDaily=(outfitId:string|null)=>outfitId?dailyFor(outfitId)[0]||null:null
    const mapAsset=(id:string|null):string|null=>!id?null:retiredAssets.has(id)?firstDaily(owner(id)):id
    const applied=before.profiles.tuling.current?.kind==='asset'?owner(before.profiles.tuling.current.id):null
    const state=structuredClone(before),finalEventIds=new Set(catalog.events.map(e=>e.id))
    for(const id of finalEventIds){retiredEvents.delete(id);retiredDrafts.delete(id)}
    state.characterAssetIds=[...new Set([...state.characterAssetIds.filter(id=>!retiredAssets.has(id)),...daily.map(s=>s.asset.id)])];state.catalogVersion=1
    state.outfitAssignments=state.outfitAssignments.filter(a=>a.item.kind==='asset'?!retiredAssets.has(a.item.id):!retiredEvents.has(a.item.id)&&!finalEventIds.has(a.item.id))
    for(const s of staged)state.outfitAssignments.push({item:{kind:'asset',id:s.asset.id},outfitId:['idle','tablet','office'].includes(s.media.kind)?s.media.outfitId:null})
    for(const e of catalog.events)state.outfitAssignments.push({item:{kind:'event',id:e.id},outfitId:staged.find(s=>s.media.id===e.mediaId)!.media.outfitId})
    for(const mode of ['wallpaper','tuling'] as const){
      const profile=state.profiles[mode]
      for(const list of profile.playlists){const items=list.items.flatMap(item=>{if(item.kind==='asset'){const id=mapAsset(item.id);return id?[{kind:'asset' as const,id}]:[]}return retiredEvents.has(item.id)?[]:[item]});list.items=items.filter((item,i)=>items.findIndex(v=>v.kind===item.kind&&v.id===item.id)===i)}
      if(profile.current?.kind==='asset'){const id=mapAsset(profile.current.id);profile.current=id?{kind:'asset',id}:null}else if(profile.current&&retiredEvents.has(profile.current.id))profile.current=null
      profile.settings.wallpaperId=mapAsset(profile.settings.wallpaperId)
      profile.settings.rotationIds=[...new Set(profile.settings.rotationIds.flatMap(id=>{const next=mapAsset(id);return next?[next]:[]}))]
      profile.settings.wallpaperAssignments=profile.settings.wallpaperAssignments.flatMap(a=>{const assetId=mapAsset(a.assetId);return assetId?[{...a,assetId}]:[]})
      profile.autoPlay=false
    }
    const tuling=state.profiles.tuling,list=tuling.playlists.find(p=>p.id===tuling.selectedPlaylistId),outfit=catalog.outfits.find(o=>o.id===(applied||state.selectedOutfitId))||catalog.outfits[0],defaults=dailyFor(outfit.id)
    if(list&&(applied||!list.items.length)){list.items=defaults.map(id=>({kind:'asset',id}));list.name=outfit.name+' · 日常';list.order='sequence';list.timing='duration'}
    if(applied&&tuling.current?.kind==='asset'){tuling.current={kind:'asset',id:defaults[0]};tuling.settings.wallpaperId=defaults[0];tuling.settings.wallpaperAssignments=tuling.settings.wallpaperAssignments.map(a=>({...a,assetId:defaults[0]}))}
    if(state.activeMode&&!state.profiles[state.activeMode].current)state.activeMode=null
    const info:FinalCatalogInfo={release:catalog.release,sha256,media:staged.map(s=>({...s.media,assetId:s.asset.id})),eventIds:catalog.events.map(e=>e.id)}
    this.db.exec('BEGIN IMMEDIATE')
    try{
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-final-recovery:'+catalog.release,JSON.stringify({at:new Date().toISOString(),before,assets:oldAssets,drafts:oldDrafts,revisions:oldRevisions,previousCatalog:prior,replaceAll}))
      for(const s of staged)this.db.prepare('INSERT INTO assets VALUES (?,?,?)').run(s.asset.id,s.file,JSON.stringify(s.asset))
      for(const e of catalog.events){const spec=structuredClone(e.spec);spec.name=e.name;spec.assetId=local.get(e.mediaId)!;spec.videoClips=spec.videoClips!.map(c=>({...c,assetId:local.get(c.assetId)!}));const parsed=this.validateEvent(spec);this.db.prepare('DELETE FROM revisions WHERE event_id=?').run(e.id);this.saveDraft(parsed);this.db.prepare('INSERT INTO revisions VALUES (?,?,?,?,?)').run(randomUUID(),e.id,1,JSON.stringify(parsed),new Date().toISOString());this.db.prepare('INSERT OR REPLACE INTO meta VALUES (?,?)').run('builtin-event:'+e.id,'installed')}
      this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('retired-content:v1',?)").run(JSON.stringify({assets:[...retiredAssets],events:[...retiredEvents],drafts:[...retiredDrafts]}))
      this.saveSettings(state.profiles.wallpaper.settings)
      this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('desktop-playback:v1',?)").run(JSON.stringify(desktopStateSchema.parse(state)))
      this.db.prepare("INSERT OR REPLACE INTO meta VALUES ('builtin-final-current',?)").run(JSON.stringify(info))
      if(replaceAll)this.db.prepare("DELETE FROM meta WHERE key='replace-final-content-request:v1'").run()
      this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  // Only a verified bundled revision can replace known original bytes. Retain IDs,
  // user metadata and every script/queue; switch immutable files in one DB boundary.
  async upgradeBuiltinMedia(key: string, eventId: string, files: { path: string; previousSha256: string; sha256: string }[], probe: (id: string, kind: Asset['kind']) => Promise<MediaInfo>, signal: AbortSignal) {
    if (!this.builtinInstalled(eventId) || this.builtinMediaUpgraded(key)) return
    const refs = new Set(this.published().filter(r => r.spec.id === eventId && r.revision === 1).flatMap(r => videoAssetIds(r.spec)))
    const staged: { before: { asset: Asset; file: string }; after: { asset: Asset; file: string }; thumbnail: string }[] = []
    const owned: string[] = [], skipped: string[] = []
    try {
      for (const asset of this.assets().filter(a => refs.has(a.id))) {
        signal.throwIfAborted()
        if (asset.source !== 'sample' || asset.kind !== 'video') { skipped.push(asset.id); continue }
        const oldPath = this.assetPath(asset.id), oldHash = await mediaHash(oldPath)
        const replacement = files.find(f => f.previousSha256 === oldHash)
        if (!replacement) { skipped.push(asset.id); continue }
        if (await mediaHash(replacement.path) !== replacement.sha256) throw new AppError('invalid_media', '内置媒体升级校验失败')
        const file = `${asset.id}.builtin-${replacement.sha256}${extname(replacement.path).toLowerCase()}`
        const path = join(this.root, 'assets', file), thumbnail = path.replace(/\.[^.]+$/, '.thumb.png')
        // A crash before the transaction may leave these deterministic staged files;
        // they cannot be the live pointer while the old hash still matches.
        owned.push(path, thumbnail)
        await copyFile(replacement.path, path)
        if (await mediaHash(path) !== replacement.sha256) throw new AppError('invalid_media', '内置媒体复制校验失败')
        this.pending.set(asset.id, path)
        let info: MediaInfo
        try { info = await probe(asset.id, asset.kind) } finally { this.pending.delete(asset.id) }
        signal.throwIfAborted()
        if (!Number.isInteger(info.width) || !Number.isInteger(info.height) || info.width < 1 || info.height < 1 || !info.durationMs || !Number.isFinite(info.durationMs) || !info.thumbnail.length) throw new AppError('invalid_media', '内置媒体无法解码')
        await writeFile(thumbnail, info.thumbnail)
        const next = { ...asset, bytes: (await stat(path)).size, width: info.width, height: info.height, durationMs: info.durationMs, url: `too-asset://media/${asset.id}?v=${replacement.sha256}`, thumbnail: `too-asset://media/${asset.id}/thumb?v=${replacement.sha256}` }
        staged.push({ before: { asset, file: basename(oldPath) }, after: { asset: next, file }, thumbnail: basename(thumbnail) })
      }
      signal.throwIfAborted()
      this.db.exec('BEGIN IMMEDIATE')
      try {
        this.db.prepare('INSERT INTO meta VALUES (?,?)').run('builtin-media:' + key, JSON.stringify({ eventId, upgradedAt: new Date().toISOString(), staged, skipped }))
        for (const item of staged) this.db.prepare('UPDATE assets SET file=?,data=? WHERE id=?').run(item.after.file, JSON.stringify(item.after.asset), item.after.asset.id)
        this.db.exec('COMMIT')
      } catch (error) { this.db.exec('ROLLBACK'); throw error }
      // Keep the original media and thumbnails for recovery; no user file is overwritten.
      owned.length = 0
    } finally {
      await Promise.allSettled(owned.map(path => rm(path, { force: true })))
    }
  }
  migrateEventCoordinates(repair: (spec: EventDraft) => EventDraft) {
    const key = 'builtin-primary-coordinates:v1'
    if (this.db.prepare('SELECT value FROM meta WHERE key=?').get(key)) return
    const drafts = this.drafts().filter(d => repair(d.spec) !== d.spec)
    const revisions = this.published().filter(r => repair(r.spec) !== r.spec)
    this.db.exec('BEGIN IMMEDIATE')
    try {
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run(key, JSON.stringify({ drafts, revisions }))
      for (const draft of drafts) this.db.prepare('UPDATE drafts SET data=? WHERE id=?').run(JSON.stringify(draftSchema.parse(repair(draft.spec))), draft.spec.id)
      for (const revision of revisions) this.db.prepare('UPDATE revisions SET data=? WHERE id=?').run(JSON.stringify(draftSchema.parse(repair(revision.spec))), revision.revisionId)
      this.db.exec('COMMIT')
    } catch (error) { this.db.exec('ROLLBACK'); throw error }
  }
  retireBuiltinSamples(matches: (spec: EventDraft) => boolean) {
    const key = 'builtin-legacy-retired:v1'
    if (this.db.prepare('SELECT value FROM meta WHERE key=?').get(key)) return
    const drafts = this.drafts().filter(d => matches(d.spec)), revisions = this.published().filter(r => matches(r.spec))
    this.db.exec('BEGIN IMMEDIATE')
    try {
      // Retain a recovery record; never delete the source assets, which may be reused.
      this.db.prepare('INSERT INTO meta VALUES (?,?)').run(key, JSON.stringify({ drafts, revisions }))
      for (const draft of drafts) this.db.prepare('DELETE FROM drafts WHERE id=?').run(draft.spec.id)
      for (const revision of revisions) this.db.prepare('DELETE FROM revisions WHERE id=?').run(revision.revisionId)
      this.db.exec('COMMIT')
    } catch (error) { this.db.exec('ROLLBACK'); throw error }
  }
  published(includeRetired=false): PublishedEvent[] { const retired=new Set(includeRetired?[]:this.retiredContent().events);return (this.db.prepare('SELECT id,revision,data,published_at FROM revisions ORDER BY rowid DESC').all() as { id: string; revision: number; data: string; published_at: string }[]).map(r => ({ revisionId: r.id, revision: r.revision, spec: draftSchema.parse(JSON.parse(r.data)), publishedAt: r.published_at })).filter(r=>!retired.has(r.spec.id)) }
  revision(id: string): PublishedEvent {
    const found = this.published().find(r => r.revisionId === id)
    if (!found) throw new AppError('event_missing', '发布版本不存在')
    this.validateEvent(found.spec)
    return found
  }
  validateEvent(spec: EventDraft) {
    const parsed = eventSpecSchema.parse(spec)
    for (const clip of videoClips(parsed)) {
      const asset = this.asset(clip.assetId)
      if (asset.kind !== 'video') throw new AppError('invalid_media', '触发壁纸需要视频素材')
      if (clip.inMs + clip.durationMs > asset.durationMs! + 100) throw new AppError('invalid_duration', '演出时长或视频裁剪范围不能超过源视频时长')
    }
    return parsed
  }
  publish(spec: EventDraft): PublishedEvent {
    const parsed = this.validateEvent(spec)
    this.db.exec('BEGIN IMMEDIATE')
    try {
      this.saveDraft(parsed)
      const row = this.db.prepare('SELECT COALESCE(MAX(revision),0)+1 AS next FROM revisions WHERE event_id=?').get(parsed.id) as { next: number }
      const result = { revisionId: randomUUID(), revision: row.next, spec: structuredClone(parsed), publishedAt: new Date().toISOString() }
      this.db.prepare('INSERT INTO revisions VALUES (?,?,?,?,?)').run(result.revisionId, parsed.id, result.revision, JSON.stringify(result.spec), result.publishedAt)
      this.db.exec('COMMIT')
      return result
    } catch (error) { this.db.exec('ROLLBACK'); throw error }
  }
  generationProjects(): GenerationProjectRecord[] {
    return (this.db.prepare('SELECT data,updated_at FROM generation_projects ORDER BY updated_at DESC').all() as { data: string; updated_at: string }[])
      .map(row => ({ project: generationProjectSchema.parse(JSON.parse(row.data)), updatedAt: row.updated_at }))
  }
  generationProject(id: string): GenerationProject {
    const row = this.db.prepare('SELECT data FROM generation_projects WHERE id=?').get(id) as { data: string } | undefined
    if (!row) throw new AppError('generation_project_missing', 'AI 创作项目不存在')
    return generationProjectSchema.parse(JSON.parse(row.data))
  }
  saveGenerationProject(project: GenerationProject) {
    const parsed = generationProjectSchema.parse(project)
    for (const node of parsed.nodes) if ('assetId' in node && node.assetId) this.asset(node.assetId)
    const now = new Date().toISOString()
    this.db.prepare('INSERT OR REPLACE INTO generation_projects VALUES (?,?,?)').run(parsed.id, JSON.stringify(parsed), now)
    return { project: parsed, updatedAt: now }
  }
  deleteGenerationProject(id: string) { this.db.prepare('DELETE FROM generation_projects WHERE id=?').run(id) }
  generationJobs(): GenerationJob[] {
    return (this.db.prepare('SELECT data FROM generation_jobs ORDER BY updated_at DESC').all() as { data: string }[]).map(row => generationJobSchema.parse(JSON.parse(row.data)))
  }
  saveGenerationJob(job: GenerationJob) {
    const parsed = generationJobSchema.parse(job)
    this.db.prepare('INSERT OR REPLACE INTO generation_jobs VALUES (?,?,?)').run(parsed.id, JSON.stringify(parsed), parsed.updatedAt)
    return parsed
  }
  /** Jobs cut off by the last exit fail. */
  failInterruptedGenerationJobs() {
    for (const job of this.generationJobs().filter(item => ['queued', 'preparing', 'running', 'cancelling'].includes(item.state))) {
      this.saveGenerationJob({ ...job, state: 'failed', progress: Math.min(job.progress, 0.99), stage: '上次运行被中断', error: 'TooDesktop 在生成完成前退出，请重新生成', updatedAt: new Date().toISOString() })
    }
  }
}
