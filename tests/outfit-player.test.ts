import { afterEach, expect, it } from 'vitest'
import { mkdtemp, writeFile, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { OutfitPlayer, outfitPlanKey } from '../packages/integrations/outfit-player.ts'
import type { WallpaperPlan } from '../packages/integrations/lively.ts'
const cleanup:(()=>Promise<void>)[]=[]
afterEach(async()=>{for(const close of cleanup.splice(0).reverse())await close()})
async function fixture(){
 const root=await mkdtemp(join(tmpdir(),'too-outfit-test-')),a=join(root,'a.mp4'),b=join(root,'b.png')
 await writeFile(a,'0123456789');await writeFile(b,'image')
 const plan:WallpaperPlan={layout:'duplicate',fit:'cover',monitors:[1,2],targets:[{path:a}],group:{id:'shirt-v1',media:[{path:a,kind:'video'},{path:b,kind:'image'}],geometry:[{width:1920,height:1080}]}}
 const player=new OutfitPlayer((await outfitPlanKey(plan))!,plan);await player.start()
 cleanup.push(async()=>{await rm(root,{recursive:true,force:true})});cleanup.push(()=>player.close())
 return {root,a,b,plan,player}
}
async function connect(player:OutfitPlayer,slot=0){
 const id=randomUUID(),controller=new AbortController(),response=await fetch(player.base+`/state?client=${id}&slot=${slot}`,{signal:controller.signal,headers:{Origin:'null'}})
 expect(response.status).toBe(200);const reader=response.body!.getReader();let buffer=''
 cleanup.push(async()=>{controller.abort();await reader.cancel().catch(()=>{})})
 return {id,async state(){while(!buffer.includes('\n\n')){const chunk=await reader.read();if(chunk.done)throw Error('stream closed');buffer+=new TextDecoder().decode(chunk.value)}const end=buffer.indexOf('\n\n'),line=buffer.slice(0,end);buffer=buffer.slice(end+2);return JSON.parse(line.slice(6))},async ack(version:number,prepared:number,index:number){return fetch(player.base+'/ready',{method:'POST',headers:{Origin:'null','Content-Type':'application/json'},body:JSON.stringify({client:id,version,prepared,index})})}}
}
it('requires every player to acknowledge all media and the current selection, including duplicate displays',async()=>{
 const {player,plan,b}=await fixture(),first=await connect(player),a=await first.state(),second=await connect(player)
 await first.state();const c=await second.state();expect({...a,audio:false}).toEqual(c);expect(a.audio).toBe(true)
 await first.ack(a.version,2,0);await second.ack(c.version,1,0)
 expect(player.ready()).toBe(false);await expect(player.wait(10)).rejects.toThrow('尚未准备好')
 await second.ack(c.version,2,0);await player.wait(100);expect(player.ready()).toBe(true)
 const pending=player.select({...plan,targets:[{path:b}]})
 const next=await first.state();await second.state();expect(next.selected).toEqual([1])
 await first.ack(a.version,2,0);expect(player.ready()).toBe(false)
 await first.ack(next.version,2,1);await second.ack(next.version,2,1);await pending
 expect(player.ready()).toBe(true)
 const update=player.settings(true,31),settings=await first.state();await second.state()
 expect(settings.selection).toBe(next.selection);expect(settings.paused).toBe(true);expect(settings.volume).toBe(31)
 await first.ack(settings.version,2,1);await second.ack(settings.version,2,1);await update
})
it('serves only indexed outfit media with bounded byte ranges and rejects foreign origins',async()=>{
 const {player}=await fixture()
 const range=await fetch(player.base+'/media/0',{headers:{Range:'bytes=2-5',Origin:'null'}})
 expect(range.status).toBe(206);expect(range.headers.get('content-range')).toBe('bytes 2-5/10');expect(await range.text()).toBe('2345')
 expect((await fetch(player.base+'/media/0',{headers:{Range:'bytes=99-'}})).status).toBe(416)
 expect((await fetch(player.base+'/media/99')).status).toBe(404)
 expect((await fetch(player.base+'/media/0',{headers:{Origin:'https://example.com'}})).status).toBe(403)
 expect((await fetch(new URL('/media/0',player.base))).status).toBe(404)
 expect((await fetch(player.base+'/ready',{method:'OPTIONS',headers:{Origin:'null','Access-Control-Request-Headers':'content-type'}})).headers.get('access-control-allow-origin')).toBe('null')
 expect((await fetch(player.base+'/ready',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({client:randomUUID(),version:1,prepared:2,index:0})})).status).toBe(403)
})
it('invalidates a prepared group when media, fit, layout or display geometry changes, but not the selected clip',async()=>{
 const {plan,b}=await fixture(),key=await outfitPlanKey(plan)
 expect(await outfitPlanKey({...plan,targets:[{path:b}]})).toBe(key)
 expect(await outfitPlanKey({...plan,fit:'contain'})).not.toBe(key)
 expect(await outfitPlanKey({...plan,group:{...plan.group!,geometry:[]}})).not.toBe(key)
 await writeFile(b,'a changed image');expect(await outfitPlanKey(plan)).not.toBe(key)
})
it('aborts preparation immediately on close and propagates actual media failures',async()=>{
 const {player}=await fixture(),client=await connect(player);await client.state()
 const waiting=player.wait();const failed=expect(waiting).rejects.toThrow('准备或播放失败')
 await fetch(player.base+'/error',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({client:client.id,message:'decoder error'})});await failed
 const other=await fixture(),pending=other.player.wait(),closed=expect(pending).rejects.toThrow('已关闭');await other.player.close();await closed
 const aborted=await fixture(),controller=new AbortController(),preparing=aborted.player.wait(45000,controller.signal),cancelled=expect(preparing).rejects.toThrow('已关闭');controller.abort();await cancelled
})
