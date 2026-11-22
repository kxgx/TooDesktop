import { afterEach, expect, it, vi } from 'vitest'
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { Store } from '../packages/core/store.ts'
import { DesktopPlayback } from '../packages/core/desktop-playback.ts'
import { characterOutfits, outfitForItem } from '../packages/core/character-catalog.ts'
import { commandSchema, desktopStateSchema } from '../packages/contracts/index.ts'
import type { EventCoordinator } from '../packages/events/coordinator.ts'
const cleanup:(()=>void)[]=[]
afterEach(()=>{cleanup.splice(0).forEach(f=>f());vi.useRealTimers()})
it('reads old desktop state with a default outfit and preserves profiles',async()=>{
 const f=await fixture(),s=f.service.snapshot(),{selectedOutfitId,outfitAssignments,favoriteOutfitIds,...legacy}=s
 expect(desktopStateSchema.parse(legacy)).toEqual(s)
 expect(selectedOutfitId).toBe('shirt-v1');expect(outfitAssignments).toEqual([]);expect(favoriteOutfitIds).toEqual([])
})
it('persists idempotent outfit favorites without changing selection, playlists or playback',async()=>{
 const f=await fixture(),before=f.service.snapshot()
 await f.service.command({type:'desktop.outfit.favorite',outfitId:'sport-v1',favorite:true})
 await f.service.command({type:'desktop.outfit.favorite',outfitId:'sport-v1',favorite:true})
 expect(f.make().snapshot()).toEqual({...before,favoriteOutfitIds:['sport-v1']})
 await expect(f.service.command({type:'desktop.outfit.favorite',outfitId:'missing',favorite:true})).rejects.toThrow('装扮不存在')
 expect(f.service.snapshot().favoriteOutfitIds).toEqual(['sport-v1'])
 await f.service.command({type:'desktop.outfit.favorite',outfitId:'sport-v1',favorite:false})
 expect(f.make().snapshot()).toEqual(before)
 expect(f.apply).not.toHaveBeenCalled();expect(f.events.trigger).not.toHaveBeenCalled()
})
it('persists outfit browsing and assignments without touching playback or playlists',async()=>{
 const f=await fixture(),r=f.publish(characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds[0]);f.service.initializeCatalog()
 const before=f.service.snapshot()
 expect(outfitForItem(before,f.asset(f.a.id),f.store.published())).toBe('shirt-v1')
 await f.service.command({type:'desktop.outfit.select',outfitId:'sport-v1'})
 await f.service.command({type:'desktop.outfit.assign',item:f.asset(f.a.id),outfitId:'sport-v1'})
 await f.service.command({type:'desktop.outfit.assign',item:{kind:'event',id:r.spec.id},outfitId:null})
 const after=f.service.snapshot()
 expect(after.profiles).toEqual(before.profiles);expect(after.activeMode).toEqual(before.activeMode)
 expect(outfitForItem(after,f.asset(f.a.id),f.store.published())).toBe('sport-v1')
 expect(outfitForItem(after,{kind:'event',id:r.spec.id},f.store.published())).toBe(null)
 expect(f.make().snapshot()).toEqual(after);expect(f.apply).not.toHaveBeenCalled();expect(f.events.trigger).not.toHaveBeenCalled()
 await expect(f.service.command({type:'desktop.outfit.select',outfitId:'missing'})).rejects.toThrow('装扮不存在')
 await expect(f.service.command({type:'desktop.outfit.assign',item:{kind:'event',id:randomUUID()},outfitId:'sport-v1'})).rejects.toThrow('尚未发布')
 expect(f.service.snapshot()).toEqual(after)
})
it('imports into the captured outfit even when browsing another outfit and validates the whole batch',async()=>{
 const f=await fixture();await f.service.command({type:'desktop.outfit.select',outfitId:'evening-v1'})
 await f.service.command({type:'desktop.library.add',assetIds:[f.a.id,f.b.id],outfitId:'sport-v1'})
 const s=f.service.snapshot();expect(s.selectedOutfitId).toBe('evening-v1')
 expect(s.outfitAssignments.map(a=>a.outfitId)).toEqual(['sport-v1','sport-v1'])
 await expect(f.service.command({type:'desktop.library.add',assetIds:[f.a.id,randomUUID()],outfitId:'shirt-v1'})).rejects.toThrow()
 expect(f.service.snapshot()).toEqual(s);expect(f.apply).not.toHaveBeenCalled()
})
async function fixture(){
 const root=mkdtempSync(join(tmpdir(),'too-desktop-modes-')),store=new Store(root)
 cleanup.push(()=>{store.close();rmSync(root,{recursive:true,force:true})})
 const file=join(root,'video.mp4');writeFileSync(file,'fixture')
 const a=await store.importFile(file,async()=>({width:1920,height:1080,durationMs:10000,thumbnail:Buffer.from('a')}))
 const b=await store.importFile(file,async()=>({width:1920,height:1080,durationMs:10000,thumbnail:Buffer.from('b')}))
 const events={busy:false,state:{phase:'idle',outcome:undefined as string|undefined},cancel:vi.fn(async()=>{events.busy=false}),trigger:vi.fn(async()=>{events.busy=true;events.state={phase:'running',outcome:undefined}})}
 const apply=vi.fn(async()=>{}),stop=vi.fn(async()=>{}),settings=vi.fn(async()=>{}),failed=vi.fn()
 const make=()=>new DesktopPlayback(store,events as unknown as EventCoordinator,apply,stop,settings,()=>[{id:'primary',name:'main',index:1,primary:true,bounds:{x:0,y:0,width:1920,height:1080},scaleFactor:1}],()=>{},()=>{},failed)
 const service=make(),asset=(id:string)=>({kind:'asset' as const,id})
 const publish=(id:string=randomUUID())=>store.publish({id,name:'test performance',assetId:a.id,durationMs:5000,actions:[],muted:true,fit:'cover'})
 return {store,service,make,a,b,apply,stop,settings,events,failed,asset,publish}
}
it('migrates legacy rotation without autoplay and keeps both modes and settings independent',async()=>{
 const f=await fixture();f.store.saveSettings({...f.store.settings(),wallpaperId:f.a.id,rotationIds:[f.a.id,f.b.id],rotationMinutes:1})
 let s=f.service.snapshot();expect(s.profiles.wallpaper.playlists[0].items).toEqual([f.asset(f.a.id),f.asset(f.b.id)]);expect(s.profiles.wallpaper.autoPlay).toBe(false)
 await f.service.play('wallpaper',f.asset(f.a.id),true)
 await f.service.settings('tuling',{volume:65,wallpaperFit:'contain'});expect(f.settings).not.toHaveBeenCalled();expect(f.apply).toHaveBeenCalledOnce()
 await f.service.play('tuling',f.asset(f.b.id),true);s=f.service.snapshot();expect(s.activeMode).toBe('tuling');expect(s.profiles.wallpaper.autoPlay).toBe(false);expect(s.profiles.wallpaper.settings.wallpaperId).toBe(f.a.id);expect(s.profiles.tuling.settings.volume).toBe(65)
 await f.service.play('wallpaper',f.asset(f.a.id));expect(f.apply).toHaveBeenLastCalledWith(expect.objectContaining({wallpaperId:f.a.id,volume:0}),expect.objectContaining({mode:'wallpaper'}));expect(f.service.snapshot().profiles.tuling.autoPlay).toBe(false)
})
it('waits for actual performance completion and stops queues on cancellation',async()=>{
 vi.useFakeTimers();const f=await fixture(),r=f.publish(),p=f.service.snapshot().profiles.tuling,list={...p.playlists[0],items:[{kind:'event' as const,id:r.spec.id},f.asset(f.b.id)]}
 await f.service.command({type:'desktop.playlist.save',mode:'tuling',playlist:list});await f.service.play('tuling',list.items[0],true)
 vi.setSystemTime(Date.now()+100000);await f.service.tick();expect(f.events.trigger).toHaveBeenCalledOnce();expect(f.service.snapshot().profiles.tuling.current?.kind).toBe('event')
 f.events.busy=false;f.events.state={phase:'idle',outcome:'completed'};await f.service.tick();expect(f.service.snapshot().profiles.tuling.current).toEqual(f.asset(f.b.id))
 await f.service.play('tuling',list.items[0],true);f.events.busy=false;f.events.state={phase:'idle',outcome:'cancelled'};await f.service.tick();expect(f.service.snapshot().profiles.tuling.autoPlay).toBe(false)
})
it('never replays saved interactive queues after restart',async()=>{
 const f=await fixture(),r=f.publish();await f.service.play('tuling',f.asset(f.a.id));await f.service.play('tuling',{kind:'event',id:r.spec.id},true)
 const restarted=f.make();await restarted.restore();expect(restarted.snapshot().profiles.tuling.current).toEqual(f.asset(f.a.id));expect(restarted.snapshot().profiles.tuling.autoPlay).toBe(false);expect(f.events.trigger).toHaveBeenCalledOnce()
})
it('rolls back a failed switch without leaving a canceled event queued',async()=>{
 const f=await fixture(),r=f.publish();await f.service.play('tuling',f.asset(f.a.id));await f.service.play('tuling',{kind:'event',id:r.spec.id},true)
 f.apply.mockRejectedValueOnce(new Error('backend failure'));await expect(f.service.play('wallpaper',f.asset(f.b.id))).rejects.toThrow('backend failure')
 expect(f.service.snapshot().activeMode).toBe('tuling');expect(f.service.snapshot().profiles.tuling.autoPlay).toBe(false);expect(f.service.snapshot().profiles.tuling.current).toEqual(f.asset(f.a.id));expect(f.apply).toHaveBeenLastCalledWith(expect.objectContaining({wallpaperId:f.a.id}),expect.objectContaining({mode:'tuling'}))
})
it('serializes switching and refuses new work after close',async()=>{
 const f=await fixture();let release!:()=>void;f.apply.mockImplementationOnce(()=>new Promise<void>(r=>release=r));const playing=f.service.play('wallpaper',f.asset(f.a.id));await Promise.resolve();await Promise.resolve()
 await expect(f.service.play('tuling',f.asset(f.b.id))).rejects.toThrow('桌面正在切换');release();await playing;await f.service.close();await expect(f.service.play('tuling',f.asset(f.b.id))).rejects.toThrow('桌面正在切换')
})
it('keeps playlist metadata changes separate from playback and rejects interactive ordinary lists',async()=>{
 const f=await fixture(),s=f.service.snapshot(),list={...s.profiles.tuling.playlists[0],id:randomUUID(),name:'my list',items:[f.asset(f.a.id),f.asset(f.b.id)]}
 await f.service.command({type:'desktop.playlist.save',mode:'tuling',playlist:list});expect(f.apply).not.toHaveBeenCalled();expect(f.service.snapshot().profiles.tuling.selectedPlaylistId).toBe(list.id)
 await f.service.next('tuling','previous');expect(f.service.snapshot().profiles.tuling.current).toEqual(f.asset(f.b.id))
 const r=f.publish();await expect(f.service.command({type:'desktop.playlist.save',mode:'wallpaper',playlist:{...list,items:[{kind:'event',id:r.spec.id}]}})).rejects.toThrow('互动演出只能')
 expect(f.service.snapshot().profiles.wallpaper.playlists).toEqual(s.profiles.wallpaper.playlists)
})
it('seeds the approved shirt catalog even when renderer requests a snapshot before builtin import',async()=>{
 const f=await fixture();expect(f.service.snapshot().characterAssetIds).toEqual([]);f.service.initializeCatalog();expect(f.service.snapshot().catalogVersion).toBe(0)
 characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds.forEach(id=>f.publish(id));f.service.initializeCatalog();const s=f.service.snapshot();expect(s.catalogVersion).toBe(1);expect(s.characterAssetIds).toEqual([f.a.id]);expect(s.profiles.tuling.playlists[0].items).toEqual([f.asset(f.a.id)])
 f.service.initializeCatalog();expect(f.service.snapshot()).toEqual(s)
})
it('falls back to the primary monitor when saved display identities are unavailable on another PC',async()=>{
 const f=await fixture();await f.service.settings('tuling',{wallpaperDisplayId:'old-computer-display'});await f.service.play('tuling',f.asset(f.a.id));expect(f.apply).toHaveBeenLastCalledWith(expect.objectContaining({wallpaperDisplayId:'primary'}),expect.objectContaining({mode:'tuling'}))
 await expect(f.service.play('wallpaper',f.asset(f.b.id),false,undefined,{type:'wallpaper.apply',assetId:f.b.id,displayId:'explicit-disconnected-display'})).rejects.toThrow('目标显示器已断开')
})
it('applies visual placement once and preserves explicit independent assignments',async()=>{
 const f=await fixture();await f.service.play('wallpaper',f.asset(f.a.id),true);f.apply.mockClear()
 await f.service.command({type:'desktop.configure',mode:'tuling',assetId:f.b.id,placement:{wallpaperLayout:'per-display',wallpaperFit:'contain',wallpaperDisplayId:'primary',wallpaperAssignments:[{displayId:'primary',assetId:f.b.id}]}})
 expect(f.apply).toHaveBeenCalledOnce();expect(f.service.snapshot().activeMode).toBe('tuling');expect(f.service.snapshot().profiles.wallpaper.autoPlay).toBe(false);expect(f.service.snapshot().profiles.tuling.settings).toEqual(expect.objectContaining({wallpaperFit:'contain',wallpaperAssignments:[{displayId:'primary',assetId:f.b.id}]}))
 await expect(f.service.command({type:'desktop.configure',mode:'tuling',assetId:f.b.id,placement:{wallpaperLayout:'per-display',wallpaperFit:'cover',wallpaperDisplayId:'primary',wallpaperAssignments:[]}})).rejects.toThrow('至少为一个屏幕');expect(f.apply).toHaveBeenCalledOnce()
})
it('adds newly installed academy media to an existing catalog without changing queues, playback, favorites or assignments',async()=>{
 const f=await fixture();characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds.forEach(id=>f.publish(id));f.service.initializeCatalog()
 await f.service.command({type:'desktop.outfit.favorite',outfitId:'academy-v1',favorite:true})
 await f.service.play('tuling',f.asset(f.a.id))
 const before=f.service.snapshot(),academy=characterOutfits.find(o=>o.id==='academy-v1')!
 for(const id of academy.eventIds)f.store.publish({id,name:'academy',assetId:f.b.id,durationMs:5000,actions:[],muted:true,fit:'cover'})
 f.apply.mockClear();f.events.trigger.mockClear();f.service.initializeCatalog()
 const after=f.service.snapshot();expect(after).toEqual({...before,characterAssetIds:[...before.characterAssetIds,f.b.id]})
 expect(outfitForItem(after,f.asset(f.b.id),f.store.published())).toBe('academy-v1')
 expect(f.apply).not.toHaveBeenCalled();expect(f.events.trigger).not.toHaveBeenCalled()
 f.service.initializeCatalog();expect(f.service.snapshot()).toEqual(after)
})
it('replaces only the selected character queue with all real outfit daily media and starts ordered playback once',async()=>{
 vi.useFakeTimers();const f=await fixture(),r=f.publish(characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds[0])
 await f.service.command({type:'desktop.outfit.assign',item:f.asset(f.b.id),outfitId:'shirt-v1'})
 await f.service.play('wallpaper',f.asset(f.a.id),true)
 const before=f.service.snapshot(),p=before.profiles.tuling,other={...p.playlists[0],id:randomUUID(),name:'另一份收藏',items:[f.asset(f.b.id)]}
 await f.service.command({type:'desktop.playlist.save',mode:'tuling',playlist:other})
 await f.service.command({type:'desktop.playlist.select',mode:'tuling',id:p.selectedPlaylistId})
 await f.service.command({type:'desktop.playlist.save',mode:'tuling',playlist:{...p.playlists[0],items:[{kind:'event',id:r.spec.id}],order:'shuffle',timing:'interval'}})
 f.apply.mockClear()
 const items=f.store.assets().map(a=>f.asset(a.id))
 const command=commandSchema.parse({type:'desktop.outfit.apply',outfitId:'shirt-v1',target:{scope:'single',displayId:'primary'}})
 if(command.type!=='desktop.outfit.apply')throw new Error('Expected an outfit command')
 await f.service.command(command)
 const after=f.service.snapshot(),profile=after.profiles.tuling,list=profile.playlists.find(l=>l.id===profile.selectedPlaylistId)!
 expect(list).toEqual(expect.objectContaining({id:p.selectedPlaylistId,name:'衬衣 · 日常',items,order:'sequence',timing:'duration'}))
 expect(profile.playlists.find(l=>l.id===other.id)).toEqual(other)
 expect(profile.current).toEqual(items[0]);expect(profile.autoPlay).toBe(true);expect(after.activeMode).toBe('tuling')
 expect(after.profiles.wallpaper).toEqual({...before.profiles.wallpaper,autoPlay:false})
 expect(f.apply).toHaveBeenCalledOnce();expect(f.events.trigger).not.toHaveBeenCalled()
 expect(f.apply).toHaveBeenLastCalledWith(expect.objectContaining({wallpaperId:items[0].id,wallpaperLayout:'single',wallpaperDisplayId:'primary',paused:false}),expect.objectContaining({mode:'tuling',state:after}))
 vi.setSystemTime(Date.now()+10001);await f.service.tick();expect(f.service.snapshot().profiles.tuling.current).toEqual(items[1])
 vi.setSystemTime(Date.now()+10001);await f.service.tick();expect(f.service.snapshot().profiles.tuling.current).toEqual(items[0])
 expect(f.events.trigger).not.toHaveBeenCalled()
})
it('uses explicit outfit overrides and rejects empty outfits or disconnected targets before any playback mutation',async()=>{
 const f=await fixture();f.publish(characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds[0])
 await f.service.command({type:'desktop.outfit.assign',item:f.asset(f.a.id),outfitId:'forest-v1'})
 const before=f.service.snapshot()
 await expect(f.service.command({type:'desktop.outfit.apply',outfitId:'shirt-v1',target:{scope:'single',displayId:'primary'}})).rejects.toThrow('暂无日常')
 await expect(f.service.command({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'single',displayId:'disconnected'}})).rejects.toThrow('显示器已断开')
 await expect(f.service.command({type:'desktop.outfit.apply',outfitId:'missing',target:{scope:'duplicate'}})).rejects.toThrow('装扮不存在')
 expect(f.service.snapshot()).toEqual(before);expect(f.apply).not.toHaveBeenCalled();expect(f.events.cancel).not.toHaveBeenCalled()
 await f.service.command({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate'}})
 expect(f.service.snapshot().profiles.tuling.playlists[0].items).toEqual([f.asset(f.a.id)])
 expect(f.apply).toHaveBeenLastCalledWith(expect.objectContaining({wallpaperLayout:'duplicate',wallpaperDisplayId:'primary'}),expect.objectContaining({mode:'tuling'}))
 expect(commandSchema.safeParse({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'single'}}).success).toBe(false)
 expect(commandSchema.safeParse({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate',displayId:'primary'},items:[]}).success).toBe(false)
})
it('keeps the old queue, settings and desktop when outfit application fails and rejects a concurrent apply',async()=>{
 const f=await fixture();await f.service.command({type:'desktop.outfit.assign',item:f.asset(f.b.id),outfitId:'forest-v1'})
 await f.service.play('wallpaper',f.asset(f.a.id))
 const before=f.service.snapshot();f.apply.mockRejectedValueOnce(new Error('engine failed'))
 await expect(f.service.command({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate'}})).rejects.toThrow('engine failed')
 expect(f.service.snapshot()).toEqual(before);expect(f.apply).toHaveBeenLastCalledWith(before.profiles.wallpaper.settings,{mode:'wallpaper',state:before})
 let release!:()=>void;f.apply.mockImplementationOnce(()=>new Promise<void>(r=>release=r))
 const pending=f.service.command({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'single',displayId:'primary'}})
 await Promise.resolve();await Promise.resolve()
 await expect(f.service.command({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate'}})).rejects.toThrow('正在切换')
 expect(f.service.snapshot()).toEqual(before);release();await pending
 expect(f.service.snapshot().activeMode).toBe('tuling');expect(f.events.trigger).not.toHaveBeenCalled()
})
