import { afterEach, expect, it, vi } from 'vitest'
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { Store } from '../packages/core/store.ts'
import { DesktopPlayback } from '../packages/core/desktop-playback.ts'
import type { EventCoordinator } from '../packages/events/coordinator.ts'
import { commandSchema, desktopStateSchema, interactionUiSchema } from '../packages/contracts/index.ts'
import { interactionRequestTypes } from '../packages/core/desktop-interaction.ts'
import { interactionBall, interactionWindow, saveBall, clampBall } from '../packages/core/interaction-geometry.ts'

const cleanup:(()=>void)[]=[]
afterEach(()=>{cleanup.splice(0).forEach(f=>f());vi.useRealTimers()})
async function fixture(){
 const root=mkdtempSync(join(tmpdir(),'too-interaction-')),store=new Store(root)
 cleanup.push(()=>{store.close();rmSync(root,{recursive:true,force:true})})
 const file=join(root,'video.mp4');writeFileSync(file,'fixture')
 const a=await store.importFile(file,async()=>({width:1920,height:1080,durationMs:10000,thumbnail:Buffer.from('a')}))
 const b=await store.importFile(file,async()=>({width:1920,height:1080,durationMs:10000,thumbnail:Buffer.from('b')}))
 const events={busy:false,state:{phase:'idle',outcome:undefined as string|undefined},cancel:vi.fn(async()=>{events.busy=false;events.state={phase:'idle',outcome:'cancelled'}}),trigger:vi.fn(async(..._args:unknown[])=>{events.busy=true;events.state={phase:'running',outcome:undefined}})}
 const apply=vi.fn(async()=>{}),stop=vi.fn(async()=>{})
 const service=new DesktopPlayback(store,events as unknown as EventCoordinator,apply,stop,vi.fn(async()=>{}),()=>[{id:'primary',name:'main',index:1,primary:true,bounds:{x:0,y:0,width:1920,height:1080},scaleFactor:1}],()=>{},()=>{},vi.fn())
 const r=store.publish({id:randomUUID(),name:'互动',assetId:a.id,durationMs:5000,actions:[],muted:true,fit:'cover'})
 await service.command({type:'desktop.outfit.assign',item:{kind:'event',id:r.spec.id},outfitId:'shirt-v1'})
 await service.command({type:'desktop.library.add',assetIds:[a.id,b.id],outfitId:'shirt-v1'})
 await service.command({type:'desktop.outfit.apply',outfitId:'shirt-v1',target:{scope:'single',displayId:'primary'}})
 const trigger=()=>service.command({type:'desktop.interaction.trigger',outfitId:'shirt-v1',eventId:r.spec.id})
 return {root,store,service,events,a,b,r,apply,stop,trigger}
}
it('inserts the latest current-outfit performance without mutating daily playback, and resumes its timer',async()=>{
 vi.useFakeTimers();const f=await fixture();vi.advanceTimersByTime(2000)
 await f.service.command({type:'desktop.outfit.select',outfitId:'forest-v1'})
 const newer=f.store.publish({...f.r.spec,name:'新版互动'}),before=f.service.snapshot()
 expect(f.service.interaction().outfitId).toBe('shirt-v1')
 await f.trigger();expect(f.events.trigger.mock.calls[0][0]).toEqual(newer)
 expect(f.service.snapshot()).toEqual(before)
 expect(f.apply).toHaveBeenCalledOnce()
 vi.advanceTimersByTime(9000);await f.service.tick();expect(f.service.snapshot()).toEqual(before)
 f.events.busy=false;f.events.state={phase:'idle',outcome:'completed'};await f.service.tick()
 expect(f.service.snapshot()).toEqual(before)
 vi.advanceTimersByTime(7999);await f.service.tick();expect(f.service.snapshot().profiles.tuling.current).toEqual(before.profiles.tuling.current)
 vi.advanceTimersByTime(1);await f.service.tick();expect(f.service.snapshot().profiles.tuling.current).toEqual(before.profiles.tuling.playlists[0].items[1])
})
it('rejects concurrent and stale outfit menus without replacing an active event',async()=>{
 const f=await fixture();await f.trigger()
 await expect(f.trigger()).rejects.toThrow('尚未结束');expect(f.events.trigger).toHaveBeenCalledOnce()
 expect(f.events.cancel).toHaveBeenCalledOnce() // only the earlier outfit application
 await f.events.cancel();f.service.settleEvents()
 await f.service.command({type:'desktop.outfit.assign',item:f.service.snapshot().profiles.tuling.current!,outfitId:'forest-v1'})
 await expect(f.trigger()).rejects.toThrow('装扮已变化')
 await f.service.play('wallpaper',{kind:'asset',id:f.b.id})
 await expect(f.trigger()).rejects.toThrow('装扮已变化')
})
it.each(['cancelled','failed'])('stops autoplay after %s while retaining current daily and queue',async outcome=>{
 const f=await fixture(),before=f.service.snapshot();await f.trigger()
 f.events.busy=false;f.events.state={phase:outcome==='failed'?'failed':'idle',outcome};f.service.settleEvents()
 const after=f.service.snapshot();expect(after).toEqual({...before,profiles:{...before.profiles,tuling:{...before.profiles.tuling,autoPlay:false}}})
})
it('retains daily playback and stops automatic rotation when event preparation rejects',async()=>{
 const f=await fixture(),before=f.service.snapshot()
 f.events.trigger.mockImplementationOnce(async()=>{f.events.state={phase:'failed',outcome:'failed'};throw new Error('演出准备失败')})
 await expect(f.trigger()).rejects.toThrow('准备失败')
 expect(f.service.snapshot()).toEqual({...before,profiles:{...before.profiles,tuling:{...before.profiles.tuling,autoPlay:false}}})
 expect(f.apply).toHaveBeenCalledOnce();expect(f.stop).not.toHaveBeenCalled()
})
it('cannot resume an old insertion after switching or stopping the desktop',async()=>{
 const f=await fixture();await f.trigger();await f.service.play('wallpaper',{kind:'asset',id:f.b.id})
 const ordinary=f.service.snapshot();f.events.state={phase:'idle',outcome:'completed'};await f.service.tick()
 expect(f.service.snapshot()).toEqual(ordinary)
 await f.service.play('tuling',{kind:'asset',id:f.a.id});await f.trigger();await f.service.stop()
 f.events.state={phase:'idle',outcome:'completed'};await f.service.tick();expect(f.service.snapshot().activeMode).toBe(null)
})
it('rejects unassigned works and missing media before touching the event engine',async()=>{
 const f=await fixture(),other=f.store.publish({...f.r.spec,id:randomUUID()})
 await expect(f.service.command({type:'desktop.interaction.trigger',outfitId:'shirt-v1',eventId:other.spec.id})).rejects.toThrow('不属于')
 rmSync(f.store.assetPath(f.a.id))
 await expect(f.trigger()).rejects.toThrow();expect(f.events.trigger).not.toHaveBeenCalled()
})
it('persists only valid widget preferences, defaults old data, and restricts floating requests',async()=>{
 const f=await fixture(),s=f.service.snapshot(),{interactionWidget,...old}=s
 expect(desktopStateSchema.parse(old)).toEqual(s)
 await f.service.command({type:'desktop.interaction.widget',patch:{enabled:false,position:{displayId:'primary',x:0,y:1}}})
 expect(f.store.desktopState().interactionWidget).toEqual({enabled:false,position:{displayId:'primary',x:0,y:1}})
 await expect(f.service.command({type:'desktop.interaction.widget',patch:{position:{displayId:'removed',x:0,y:0}}})).rejects.toThrow('已断开')
 expect(commandSchema.safeParse({type:'desktop.interaction.widget',patch:{position:{displayId:'primary',x:NaN,y:2}}}).success).toBe(false)
 for(const type of ['snapshot','desktop.play','assets.import','event.publish','assistant.task.send'])expect(interactionRequestTypes.has(type)).toBe(false)
 expect(interactionUiSchema.safeParse({type:'drag-update',hwnd:12}).success).toBe(false)
})
it('keeps ball and both menu placements inside negative-origin and disconnected monitor work areas',()=>{
 const displays=[{id:'left',primary:false,workArea:{x:-1536,y:80,width:1536,height:824}},{id:'main',primary:true,workArea:{x:0,y:0,width:1920,height:1040}}]
 for(const d of displays)for(const x of [0,1])for(const y of [0,1]){
   const b=interactionBall(displays,{displayId:d.id,x,y}),v=interactionWindow(b,d.workArea,true)
   const closed=interactionWindow(b,d.workArea,false)
   expect(closed.bounds).toEqual(v.bounds);expect(closed.layout.ball).toEqual(v.layout.ball);expect(closed.layout.menu).toBe(null)
   expect(v.bounds.x).toBeGreaterThanOrEqual(d.workArea.x);expect(v.bounds.y).toBeGreaterThanOrEqual(d.workArea.y)
   expect(v.bounds.x+v.bounds.width).toBeLessThanOrEqual(d.workArea.x+d.workArea.width)
   expect(v.bounds.y+v.bounds.height).toBeLessThanOrEqual(d.workArea.y+d.workArea.height)
   expect(interactionBall(displays,saveBall(b,d))).toEqual(b)
 }
 expect(interactionBall(displays,{displayId:'gone',x:1,y:1}).x).toBeGreaterThanOrEqual(0)
 expect(clampBall({x:-3000,y:5000,width:56,height:56},displays[0].workArea)).toEqual({x:-1536,y:848,width:56,height:56})
})
