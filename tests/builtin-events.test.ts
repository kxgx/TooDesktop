import {afterEach,expect,it} from 'vitest'
import {existsSync,mkdtempSync,readFileSync,writeFileSync,mkdirSync,readdirSync,rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join,resolve} from 'node:path'
import {createHash} from 'node:crypto'
import {DatabaseSync} from 'node:sqlite'
import {Store} from '../packages/core/store.ts'
import {ensureFinalBuiltinContent,validateFinalCatalog} from '../packages/core/builtin-content.ts'
import {outfitContent,visibleCharacterOutfitIds} from '../packages/core/character-catalog.ts'
import {desktopStateSchema,draftSchema,eventSpecSchema,type Snapshot,type Asset} from '../packages/contracts/index.ts'
import defaultChoreography from '../resources/builtin-events/default-skin-choreography-v1.json'
const real=validateFinalCatalog(JSON.parse(readFileSync('resources/builtin-events/catalog.json','utf8'))),cleanup:(()=>void)[]=[]
afterEach(()=>{for(const f of cleanup.splice(0).reverse())f()})
function fixture(outfitId='shirt-v1'){
 const root=mkdtempSync(join(tmpdir(),'too-final-media-')),directory=join(root,'bundled'),data=join(root,'data');mkdirSync(directory)
 const catalog=structuredClone(real);catalog.outfits=catalog.outfits.filter(o=>o.id===outfitId);catalog.media=catalog.media.filter(m=>m.outfitId===catalog.outfits[0].id);catalog.events=catalog.events.filter(e=>catalog.media.some(m=>m.id===e.mediaId))
 for(const m of catalog.media){const bytes=Buffer.from(m.id);m.bytes=bytes.length;m.sha256=createHash('sha256').update(bytes).digest('hex');writeFileSync(join(directory,m.file),bytes)}
 const save=()=>writeFileSync(join(directory,'catalog.json'),JSON.stringify(catalog));save()
 const store=new Store(data);store.saveDesktopState(store.desktopState());cleanup.push(()=>{store.close();rmSync(root,{recursive:true,force:true})})
 const probe=async(id:string,_kind:Asset['kind'])=>{const media=catalog.media.find(m=>m.id===readFileSync(store.assetPath(id),'utf8'))!;return{width:media.width,height:media.height,durationMs:media.durationMs,thumbnail:Buffer.from('thumbnail')}}
 return{root,directory,store,catalog,save,probe}
}
async function oldContent(f:ReturnType<typeof fixture>){
 const old=join(f.root,'old.mp4');writeFileSync(old,'previous-user-media');const probe=async()=>({width:1280,height:720,durationMs:16000,thumbnail:Buffer.from('old-thumb')})
 const sample=await f.store.importFile(old,probe,'sample'),custom=await f.store.importFile(old,probe,'import')
 const spec=structuredClone(f.catalog.events[0].spec);spec.assetId=sample.id;spec.videoClips=spec.videoClips!.map(c=>({...c,assetId:sample.id}));f.store.importEvent(spec,'published',undefined,true)
 const state=f.store.desktopState();state.activeMode='tuling';state.favoriteOutfitIds=['shirt-v1'];state.profiles.tuling.current={kind:'asset',id:sample.id};state.profiles.tuling.settings.wallpaperId=sample.id;state.profiles.tuling.settings.wallpaperDisplayId='kept-display';state.profiles.tuling.playlists[0].items=[{kind:'asset',id:sample.id}];f.store.saveDesktopState(state)
 return{sample,custom,state}
}
function requestReplacement(f:ReturnType<typeof fixture>,override:Record<string,unknown>={}){const db=new DatabaseSync(join(f.store.root,'too-desktop.sqlite'));db.prepare('INSERT OR REPLACE INTO meta VALUES (?,?)').run('replace-final-content-request:v1',JSON.stringify({release:f.catalog.release,assetIds:f.store.assets().map(a=>a.id),draftIds:f.store.drafts().map(d=>d.spec.id),revisionIds:f.store.published().map(r=>r.revisionId),...override}));db.close()}

// The videos are not part of the open-source repository; this check runs only where they are present.
it.skipIf(!existsSync(resolve('resources/builtin-events',real.media[0].file)))('contains the fourteen approved independent 7-video sets, without RPS or unassigned references',()=>{
 expect(real.outfits.map(o=>o.id)).toEqual(visibleCharacterOutfitIds);expect(real.media).toHaveLength(98);expect(real.events).toHaveLength(42)
 for(const media of real.media){const bytes=readFileSync(resolve('resources/builtin-events',media.file));expect(bytes.length,media.name).toBe(media.bytes);expect(createHash('sha256').update(bytes).digest('hex'),media.name).toBe(media.sha256)}
 expect(real.media.every(m=>!/[剪刀石头布]/.test(m.name))).toBe(true)
 const templates=Object.fromEntries(['wipe','good-shot','drag'].map(kind=>[kind,JSON.parse(readFileSync('resources/builtin-events/templates/'+kind+'.json','utf8'))]))
 for(const event of real.events){const media=real.media.find(m=>m.id===event.mediaId)!,template=templates[media.kind];expect(event.spec.actions.map(a=>a.kind)).toEqual(template.actions.map((a:{kind:string})=>a.kind));expect(event.spec.videoClips![0].durationMs).toBe(media.durationMs);for(const a of event.spec.actions)if(a.kind==='force-field'||a.kind==='icons-fall')expect(a.coordinateSpace).toBe('primary');expect(event.spec.durationMs).toBeGreaterThanOrEqual(media.durationMs)}
},15000)

it('installs once, separates daily/event/music ownership and does not apply the desktop',async()=>{
 const f=fixture();await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 expect(f.store.assets()).toHaveLength(7);expect(f.store.published()).toHaveLength(3);expect(f.store.drafts()).toHaveLength(3)
 const state=f.store.desktopState(),snapshot={assets:f.store.assets(),published:f.store.published(),desktop:state} as Snapshot
 expect(outfitContent(snapshot,'shirt-v1').assets).toHaveLength(3);expect(outfitContent(snapshot,'shirt-v1').published).toHaveLength(3);expect(state.activeMode).toBeNull()
 const before={assets:f.store.assets(),events:f.store.published(),state};await ensureFinalBuiltinContent(f.store,f.directory,async()=>{throw Error('Repeated startup must not re-probe')});expect({assets:f.store.assets(),events:f.store.published(),state:f.store.desktopState()}).toEqual(before)
})

it('migrates old defaults while preserving imports, recovery files, screens and favorites',async()=>{
 const f=fixture(),old=await oldContent(f);await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 expect(f.store.assets()).toHaveLength(8);expect(f.store.assets().some(a=>a.id===old.custom.id)).toBe(true);expect(f.store.assets().some(a=>a.id===old.sample.id)).toBe(false);expect(f.store.asset(old.sample.id).id).toBe(old.sample.id)
 const state=f.store.desktopState();expect(state.favoriteOutfitIds).toEqual(old.state.favoriteOutfitIds);expect(state.profiles.tuling.settings.wallpaperDisplayId).toBe('kept-display');expect(state.profiles.tuling.playlists[0].items).toHaveLength(3);expect(state.profiles.tuling.current?.id).not.toBe(old.sample.id);expect(state.profiles.tuling.autoPlay).toBe(false);expect(desktopStateSchema.safeParse(state).success).toBe(true)
})

it('retires all current dev content only for an explicit snapshot-matched request',async()=>{
 const f=fixture(),old=await oldContent(f);requestReplacement(f);await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 expect(f.store.assets()).toHaveLength(7);expect(f.store.asset(old.custom.id)).toMatchObject({id:old.custom.id});expect(f.store.assets(true)).toHaveLength(9)
 const db=new DatabaseSync(join(f.store.root,'too-desktop.sqlite'));expect(db.prepare("SELECT value FROM meta WHERE key='replace-final-content-request:v1'").get()).toBeUndefined();expect(db.prepare('SELECT value FROM meta WHERE key=?').get('builtin-final-recovery:'+f.catalog.release)).toBeDefined();db.close()
})

it('rolls back everything when content changed after the replacement snapshot',async()=>{
 const f=fixture();await oldContent(f);requestReplacement(f,{assetIds:[]});const before={assets:f.store.assets(),events:f.store.published(),state:f.store.desktopState()},files=readdirSync(join(f.store.root,'assets')).sort()
 await expect(ensureFinalBuiltinContent(f.store,f.directory,f.probe)).rejects.toThrow('旧内容已变化');expect({assets:f.store.assets(),events:f.store.published(),state:f.store.desktopState()}).toEqual(before);expect(readdirSync(join(f.store.root,'assets')).sort()).toEqual(files);expect(f.store.finalCatalogInfo()).toBeUndefined()
})

it('rejects damaged media before staging or publishing anything',async()=>{
 const f=fixture();writeFileSync(join(f.directory,f.catalog.media.at(-1)!.file),'broken');await expect(ensureFinalBuiltinContent(f.store,f.directory,f.probe)).rejects.toThrow('最终视频');expect(f.store.assets()).toHaveLength(0);expect(f.store.published()).toHaveLength(0);expect(readdirSync(join(f.store.root,'assets'))).toHaveLength(0)
})

it('cleans staged files on a late decoder failure and can retry safely',async()=>{
 const f=fixture();let calls=0;await expect(ensureFinalBuiltinContent(f.store,f.directory,async(id,kind)=>{if(++calls===5)throw Error('Decoder failed');return f.probe(id,kind)})).rejects.toThrow('Decoder failed');expect(f.store.assets()).toHaveLength(0);expect(readdirSync(join(f.store.root,'assets'))).toHaveLength(0);await ensureFinalBuiltinContent(f.store,f.directory,f.probe);expect(f.store.published()).toHaveLength(3)
})

it('rejects duplicate or wrong interactive bindings',()=>{const invalid=structuredClone(real);invalid.events[1].mediaId=invalid.events[0].mediaId;expect(()=>validateFinalCatalog(invalid)).toThrow('互动素材引用无效')})

it('adds a complete outfit without replacing old asset IDs, user-edited scripts or current queues and playback settings',async()=>{
 const f=fixture();await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const edited=structuredClone(f.store.drafts()[0].spec);edited.name='用户保留的编排';f.store.saveDraft(edited)
 const state=f.store.desktopState(),daily=state.characterAssetIds;state.activeMode='tuling';state.favoriteOutfitIds=['shirt-v1'];state.profiles.tuling.current={kind:'asset',id:daily[1]};state.profiles.tuling.settings.wallpaperId=daily[1];state.profiles.tuling.settings.wallpaperDisplayId='kept-screen';state.profiles.tuling.autoPlay=true;state.profiles.tuling.playlists[0].items=daily.slice().reverse().map(id=>({kind:'asset',id}));f.store.saveDesktopState(state)
 const before={assets:f.store.assets(),drafts:f.store.drafts(),published:f.store.published(),state:f.store.desktopState()}
 const outfit=real.outfits.find(o=>o.id!=='shirt-v1')!,media=real.media.filter(m=>m.outfitId===outfit.id).map(m=>structuredClone(m))
 for(const m of media){const bytes=Buffer.from(m.id);m.bytes=bytes.length;m.sha256=createHash('sha256').update(bytes).digest('hex');writeFileSync(join(f.directory,m.file),bytes)}
 f.catalog.outfits.push(outfit);f.catalog.media.push(...media);f.catalog.events.push(...real.events.filter(e=>media.some(m=>m.id===e.mediaId)));f.catalog.release='final-20261109-addition';f.save()
 let probes=0;await ensureFinalBuiltinContent(f.store,f.directory,async(id,kind)=>{probes++;return f.probe(id,kind)})
 expect(probes).toBe(7);expect(f.store.assets().filter(a=>before.assets.some(old=>old.id===a.id))).toEqual(before.assets);expect(f.store.drafts().filter(d=>before.drafts.some(old=>old.spec.id===d.spec.id))).toEqual(before.drafts);expect(f.store.published().filter(r=>before.published.some(old=>old.revisionId===r.revisionId))).toEqual(before.published)
 const after=f.store.desktopState();expect(after.profiles).toEqual(before.state.profiles);expect(after.favoriteOutfitIds).toEqual(before.state.favoriteOutfitIds);expect(after.selectedOutfitId).toBe(before.state.selectedOutfitId);expect(after.characterAssetIds).toHaveLength(before.state.characterAssetIds.length+3);expect(after.outfitAssignments.filter(a=>before.state.outfitAssignments.some(old=>old.item.id===a.item.id&&old.item.kind===a.item.kind))).toEqual(before.state.outfitAssignments)
 expect(f.store.assets()).toHaveLength(14);expect(f.store.published()).toHaveLength(6);const installed={assets:f.store.assets(),state:after};await ensureFinalBuiltinContent(f.store,f.directory,async()=>{throw Error('Unexpected repeat probe')});expect({assets:f.store.assets(),state:f.store.desktopState()}).toEqual(installed)
})

it('renames the approved default skin without reimport, new revisions or losing edited names/actions',async()=>{
 const f=fixture(),outfit=structuredClone(real.outfits.find(o=>o.id==='original-4k-v1')!),media=structuredClone(real.media.filter(m=>m.outfitId===outfit.id)),events=structuredClone(real.events.filter(e=>media.some(m=>m.id===e.mediaId)))
 outfit.name='原版 4K';for(const m of media){m.name=m.name.replace('默认皮肤','原版 4K');const bytes=Buffer.from(m.id);m.bytes=bytes.length;m.sha256=createHash('sha256').update(bytes).digest('hex');writeFileSync(join(f.directory,m.file),bytes)}
 for(const e of events)e.spec.name=e.name=e.name.replace('默认皮肤','原版 4K')
 f.catalog.outfits.push(outfit);f.catalog.media.push(...media);f.catalog.events.push(...events);f.save();await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const custom=f.store.drafts().find(d=>d.spec.id===events[0].id)!;custom.spec.name='用户自己的名字';f.store.saveDraft(custom.spec)
 const before={assets:f.store.assets(),drafts:f.store.drafts(),published:f.store.published(),desktop:f.store.desktopState()}
 outfit.name='默认皮肤';for(const m of media)m.name=m.name.replace('原版 4K','默认皮肤');for(const e of events)e.spec.name=e.name=e.name.replace('原版 4K','默认皮肤');f.save()
 await ensureFinalBuiltinContent(f.store,f.directory,async()=>{throw Error('Name correction must not decode/import again')})
 const after={assets:f.store.assets(),drafts:f.store.drafts(),published:f.store.published(),desktop:f.store.desktopState()}
 const normalize=(value:unknown)=>JSON.parse(JSON.stringify(value).replaceAll('原版 4K','默认皮肤'))
 expect(after).toEqual(normalize(before));expect(after.drafts.find(d=>d.spec.id===custom.spec.id)!.spec.name).toBe('用户自己的名字')
 await ensureFinalBuiltinContent(f.store,f.directory,async()=>{throw Error('Repeated startup must be unchanged')});expect(f.store.desktopState()).toEqual(before.desktop)
 f.catalog.media[0].width++;f.save();await expect(ensureFinalBuiltinContent(f.store,f.directory,f.probe)).rejects.toThrow('新的目录版本')
})

it('aborts before committing a partially decoded catalog and removes its staged files',async()=>{const f=fixture(),controller=new AbortController();let count=0;await expect(ensureFinalBuiltinContent(f.store,f.directory,async(id,kind)=>{const value=await f.probe(id,kind);if(++count===4)controller.abort(Error('Shutting down'));return value},controller.signal)).rejects.toThrow('Shutting down');expect(f.store.assets()).toHaveLength(0);expect(f.store.finalCatalogInfo()).toBeUndefined();expect(readdirSync(join(f.store.root,'assets'))).toHaveLength(0)})

it('refreshes default media atomically while preserving asset identities, edited scripts, revisions and the active queue',async()=>{
 const f=fixture('original-4k-v1');await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const edited=f.store.drafts()[0].spec;edited.name='我的演出';f.store.saveDraft(edited)
 const state=f.store.desktopState();state.favoriteOutfitIds=['original-4k-v1'];state.profiles.tuling.current={kind:'asset',id:state.characterAssetIds[1]};f.store.saveDesktopState(state)
 const before={assets:f.store.assets(),drafts:f.store.drafts(),published:f.store.published(),state:f.store.desktopState()},oldPath=f.store.assetPath(before.assets[0].id)
 f.catalog.release='final-20261109-refresh';for(const m of f.catalog.media.slice(0,2)){const bytes=Buffer.from(m.id+'\n');m.bytes=bytes.length;m.sha256=createHash('sha256').update(bytes).digest('hex');writeFileSync(join(f.directory,m.file),bytes)}f.save()
 let count=0;const probe=async(id:string,kind:Asset['kind'])=>{count++;const media=f.catalog.media.find(m=>m.id===readFileSync(f.store.assetPath(id),'utf8').trim())!;return{width:media.width,height:media.height,durationMs:media.durationMs,thumbnail:Buffer.from('new thumbnail')}}
 await ensureFinalBuiltinContent(f.store,f.directory,probe);expect(count).toBe(2)
 expect(f.store.assets().map(a=>a.id).sort()).toEqual(before.assets.map(a=>a.id).sort());expect(f.store.drafts()).toEqual(before.drafts);expect(f.store.published()).toEqual(before.published);expect(f.store.desktopState()).toEqual(before.state);expect(readFileSync(oldPath).length).toBeGreaterThan(0)
 const after=f.store.assets();await ensureFinalBuiltinContent(f.store,f.directory,async()=>{throw Error('Already applied')});expect(f.store.assets()).toEqual(after)
})

it('rolls back a default refresh on late decode failure, and rejects a locally altered source',async()=>{
 const f=fixture('original-4k-v1');await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const before={assets:f.store.assets(),info:f.store.finalCatalogInfo(),state:f.store.desktopState()},files=readdirSync(join(f.store.root,'assets')).sort()
 f.catalog.release='final-20261109-refresh';for(const m of f.catalog.media.slice(0,2)){const bytes=Buffer.from(m.id+'\n');m.bytes=bytes.length;m.sha256=createHash('sha256').update(bytes).digest('hex');writeFileSync(join(f.directory,m.file),bytes)}f.save()
 let calls=0;await expect(ensureFinalBuiltinContent(f.store,f.directory,async()=>{if(++calls===2)throw Error('Decode failed');return{width:f.catalog.media[0].width,height:f.catalog.media[0].height,durationMs:f.catalog.media[0].durationMs,thumbnail:Buffer.from('new')}})).rejects.toThrow('Decode failed')
 expect({assets:f.store.assets(),info:f.store.finalCatalogInfo(),state:f.store.desktopState()}).toEqual(before);expect(readdirSync(join(f.store.root,'assets')).sort()).toEqual(files)
 writeFileSync(f.store.assetPath(before.info!.media[0].assetId),'user altered');await expect(ensureFinalBuiltinContent(f.store,f.directory,f.probe)).rejects.toThrow('当前素材已修改');expect(f.store.finalCatalogInfo()).toEqual(before.info)
})

it('aligns only unchanged default performances, preserving custom edits, identities, names and playback state',async()=>{
 const f=fixture('original-4k-v1');await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const repairs=defaultChoreography.repairs.map(r=>({...r,sha256:f.catalog.media.find(m=>m.id===r.mediaId)!.sha256,before:draftSchema.parse(r.before),previous:draftSchema.parse(r.previous),after:eventSpecSchema.parse(r.after)}))
 const edited=f.store.drafts().find(d=>d.spec.id===repairs[0].before.id)!.spec;edited.actions[1].atMs+=20;edited.actionLinks![0].sourceMs+=20;f.store.saveDraft(edited)
 const renamed=f.store.drafts().find(d=>d.spec.id===repairs[1].before.id)!.spec;renamed.name='自己的擦玻璃';f.store.saveDraft(renamed)
 const before={assets:f.store.assets(),published:f.store.published(),state:f.store.desktopState(),drafts:f.store.drafts()}
 f.store.repairDefaultSkinChoreography(repairs)
 expect(f.store.assets()).toEqual(before.assets);expect(f.store.desktopState()).toEqual(before.state)
 expect(f.store.drafts().find(d=>d.spec.id===edited.id)!.spec).toEqual(edited)
 expect(f.store.drafts().find(d=>d.spec.id===renamed.id)!.spec.name).toBe(renamed.name)
 const after=f.store.published()
 expect(after.map(({spec,...identity})=>identity)).toEqual(before.published.map(({spec,...identity})=>identity))
 for(const r of after){const patch=repairs.find(p=>p.after.id===r.spec.id)!;expect(r.spec.actions).toEqual(patch.after.actions);expect(r.spec.actionLinks).toEqual(patch.after.actionLinks)}
 const installed=f.store.drafts();f.store.repairDefaultSkinChoreography(repairs);expect(f.store.drafts()).toEqual(installed)
})

it('requires the reviewed media hash and rolls choreography back atomically on write failure',async()=>{
 const f=fixture('original-4k-v1');await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const repairs=defaultChoreography.repairs.map(r=>({...r,sha256:f.catalog.media.find(m=>m.id===r.mediaId)!.sha256,before:draftSchema.parse(r.before),previous:draftSchema.parse(r.previous),after:eventSpecSchema.parse(r.after)})),before={drafts:f.store.drafts(),published:f.store.published()}
 f.store.repairDefaultSkinChoreography(repairs.map(r=>({...r,sha256:'0'.repeat(64)})));expect({drafts:f.store.drafts(),published:f.store.published()}).toEqual(before)
 const db=new DatabaseSync(join(f.store.root,'too-desktop.sqlite'))
 try{db.exec("CREATE TRIGGER fail_choreography BEFORE UPDATE ON revisions BEGIN SELECT RAISE(ABORT,'stop repair'); END;");expect(()=>f.store.repairDefaultSkinChoreography(repairs)).toThrow('stop repair');expect({drafts:f.store.drafts(),published:f.store.published()}).toEqual(before);expect(db.prepare("SELECT value FROM meta WHERE key='builtin-choreography:default-skin-r618-v2'").get()).toBeUndefined();db.exec('DROP TRIGGER fail_choreography');f.store.repairDefaultSkinChoreography(repairs);expect(f.store.published()).not.toEqual(before.published)}finally{db.close()}
})

it('enables original audio for reviewed v1 alignment without touching historical revisions or custom edits',async()=>{
 const f=fixture('original-4k-v1');await ensureFinalBuiltinContent(f.store,f.directory,f.probe)
 const repairs=defaultChoreography.repairs.map(r=>({...r,sha256:f.catalog.media.find(m=>m.id===r.mediaId)!.sha256,before:draftSchema.parse(r.before),previous:draftSchema.parse(r.previous),after:eventSpecSchema.parse(r.after)})),r=repairs[0],assetId=f.store.finalCatalogInfo()!.media.find(m=>m.id===r.mediaId)!.assetId
 const previous={...r.previous,name:'我的名字',assetId,videoClips:r.previous.videoClips!.map(c=>({...c,assetId}))};f.store.saveDraft(previous);const latest=f.store.publish(previous),historical=f.store.published().find(v=>v.spec.id===previous.id&&v.revision===1)!
 f.store.repairDefaultSkinChoreography(repairs)
 const next=f.store.published().find(v=>v.revisionId===latest.revisionId)!;expect(next.spec).toMatchObject({name:'我的名字',muted:false});expect(next.spec.actions).toEqual(previous.actions);expect(f.store.published().find(v=>v.revisionId===historical.revisionId)).toEqual(historical)
})
