import {expect,it,vi} from 'vitest'
import {randomUUID} from 'node:crypto'
import {AgentService} from '../packages/agent/service.ts'
import {mkdtempSync,mkdirSync,writeFileSync,existsSync,readFileSync,rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
const tick=()=>new Promise(r=>setTimeout(r,0))
function fixture(){
 let release!:()=>void;const gate=new Promise<void>(r=>release=r),game={id:randomUUID(),name:'影之刃零',aliases:['影之刃0']},launch=vi.fn(async()=>({text:'启动请求已发送'})),beforeAction=vi.fn(async()=>gate),assetId=randomUUID(),request=vi.fn(async()=>({ok:true}))
 const snapshot={assets:[{id:assetId,name:'日常视频',kind:'video'}],displays:[{id:'display',name:'主屏'}],settings:{wallpaperId:assetId,wallpaperAssignments:[],wallpaperLayout:'duplicate',wallpaperFit:'cover'},wallpaperStatus:'ready'}
 const service=Object.create(AgentService.prototype) as any
 service.port={games:{list:()=>[game],launch},beforeAction};service.core={snapshot:()=>snapshot,request};service.active={task:{sessionId:randomUUID()}}
 return{service,release,game,launch,beforeAction,assetId,request}
}
it('does not launch a game until the companion speech gate completes',async()=>{
 const f=fixture(),running=f.service.executeTool('game_launch',{id:f.game.id},new AbortController().signal)
 await tick();expect(f.beforeAction).toHaveBeenCalledWith(expect.stringContaining('影之刃零'),expect.any(AbortSignal));expect(f.launch).not.toHaveBeenCalled()
 f.release();await running;expect(f.launch).toHaveBeenCalledOnce()
})
it('does not apply wallpaper until speech completes, and rejects aborts after the gate',async()=>{
 const f=fixture(),controller=new AbortController(),running=f.service.executeTool('wallpaper_apply',{assetId:f.assetId,displayId:'display',scope:'duplicate',fit:'cover'},controller.signal)
 const rejected=expect(running).rejects.toMatchObject({name:'AbortError'});await tick();expect(f.request).not.toHaveBeenCalled();controller.abort();f.release();await rejected;expect(f.request).not.toHaveBeenCalled()
})
it('keeps invalid game requests from speaking or executing anything',async()=>{
 const f=fixture();await expect(f.service.executeTool('game_launch',{id:randomUUID()},new AbortController().signal)).rejects.toThrow('不在');expect(f.beforeAction).not.toHaveBeenCalled();expect(f.launch).not.toHaveBeenCalled()
})

it('deletes the selected companion transcript and receipts while preserving another session and external data',async()=>{
 const root=mkdtempSync(join(tmpdir(),'too-clear-companion-')),outside=join(root,'old-assistant.txt');writeFileSync(outside,'preserved')
 const service=new AgentService(join(root,'companion-agent'),{node:'unused',host:'unused'},{} as never,{} as never,()=>{},()=>{})
 try{
  const current=service.store.create(),other=service.store.create(),path=join(root,'companion-agent','sessions',current.id),kept=join(root,'companion-agent','sessions',other.id);mkdirSync(path,{recursive:true});mkdirSync(kept,{recursive:true});writeFileSync(join(path,'chat.jsonl'),'private current history');writeFileSync(join(kept,'chat.jsonl'),'other history')
  const taskId=randomUUID();service.store.createTask({id:taskId,sessionId:current.id,phase:'completed',stage:'done',createdAt:'',updatedAt:''},randomUUID());service.store.createStep({id:'receipt',taskId,sessionId:current.id,tool:'games_list',state:'completed',label:'名单'},'{}')
  await service.clearHistory(current.id);expect(existsSync(path)).toBe(false);expect(service.store.tasks()).toHaveLength(0);expect(service.store.steps(current.id)).toHaveLength(0);expect(service.store.session(other.id).id).toBe(other.id);expect(readFileSync(join(kept,'chat.jsonl'),'utf8')).toBe('other history');expect(readFileSync(outside,'utf8')).toBe('preserved')
 }finally{await service.close();rmSync(root,{recursive:true,force:true})}
})
