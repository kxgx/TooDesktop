import { EventEmitter } from 'node:events'
import { randomUUID } from 'node:crypto'
import { afterEach, expect, it, vi } from 'vitest'
import { EventCoordinator, type MediaCallbacks, type NativePort } from '../packages/events/coordinator.ts'
import type { Asset, PublishedEvent } from '../packages/contracts/index.ts'
const asset:Asset={id:randomUUID(),name:'video',kind:'video',createdAt:'',bytes:1,width:1280,height:720,durationMs:3000,url:'too-asset://test',thumbnail:'',source:'sample'}
const revision:PublishedEvent={revisionId:randomUUID(),revision:1,publishedAt:'',spec:{id:randomUUID(),name:'event',assetId:asset.id,durationMs:3000,actions:[],fit:'cover',muted:true}}
const active:EventCoordinator[]=[]
afterEach(async()=>{for(const c of active.splice(0))await c.cancel()})
function deferred<T>(){let resolve!:(v:T)=>void;return {promise:new Promise<T>(r=>resolve=r),resolve:(v:T)=>resolve(v)}}
class Native extends EventEmitter implements NativePort{
 open=vi.fn(async()=>{})
 request=vi.fn(async()=>({}))
 send(type:string){if(type==='cancel')this.emit('restored',{reason:'cancelled',errors:[]})}
 close(){}
 async waitForRecovery(){return true}
}
it('covers preparation until a decoded overlay is attached and native start has succeeded',async()=>{
 const native=new Native(),prepared=deferred<{play():void;close():void;handle:number}>(),release=vi.fn(),calls:string[]=[]
 native.request.mockImplementation(async()=>{calls.push('native');return {}})
 const c=new EventCoordinator('',{prepare:()=>prepared.promise},()=>{},false,()=>native);active.push(c)
 c.loading={begin:async()=>{calls.push('loading');return release}}
 const pending=c.trigger(revision,asset)
 await vi.waitFor(()=>expect(native.open).toHaveBeenCalledOnce());expect(release).not.toHaveBeenCalled()
 prepared.resolve({handle:123,play(){calls.push('play')},close(){}});await pending
 expect(calls).toEqual(['loading','native','native','play']);expect(release).toHaveBeenCalledOnce();expect(c.state.phase).toBe('running')
})
it('cancellation during pending loading aborts its lease and never opens native input',async()=>{
 const native=new Native(),cover=deferred<()=>void>(),release=vi.fn();let signal:AbortSignal|undefined
 const c=new EventCoordinator('',{prepare:async()=>({play(){},close(){}})},()=>{},false,()=>native);active.push(c)
 c.loading={begin:async(_displays,s)=>{signal=s;return cover.promise}}
 const pending=c.trigger(revision,asset);await c.cancel();expect(signal?.aborted).toBe(true)
 cover.resolve(release);await pending;expect(release).toHaveBeenCalledOnce();expect(native.open).not.toHaveBeenCalled();expect(c.state.phase).toBe('idle')
})
it('a media preparation failure releases the cover and retains the real error',async()=>{
 const release=vi.fn(),native=new Native(),c=new EventCoordinator('',{prepare:async()=>{throw new Error('decode failed')}},()=>{},false,()=>native);active.push(c)
 c.loading={begin:async()=>release}
 await expect(c.trigger(revision,asset)).rejects.toThrow('decode failed');expect(release).toHaveBeenCalledOnce();expect(c.state.phase).toBe('failed')
})
it('releases late buffering covers without dismissing a newer buffering interval',async()=>{
 const native=new Native();let media!:MediaCallbacks
 const c=new EventCoordinator('',{prepare:async(_s,_a,callbacks)=>{media=callbacks;return {play(){},close(){}}}},()=>{},false,()=>native);active.push(c)
 const first=deferred<()=>void>(),second=deferred<()=>void>(),oldRelease=vi.fn(),newRelease=vi.fn(),prepareRelease=vi.fn();let count=0
 c.loading={begin:async()=>++count===1?prepareRelease:count===2?first.promise:second.promise}
 await c.trigger(revision,asset)
 media.waiting?.(true);media.waiting?.(false);media.waiting?.(true)
 first.resolve(oldRelease);second.resolve(newRelease);await vi.waitFor(()=>expect(oldRelease).toHaveBeenCalledOnce())
 expect(newRelease).not.toHaveBeenCalled();media.waiting?.(false);expect(newRelease).toHaveBeenCalledOnce()
})
