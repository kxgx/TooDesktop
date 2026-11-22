import { afterEach, expect, it, vi } from 'vitest'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { InferenceResources } from '../packages/ai/resources.ts'
import { H3IntentPreparer, validateIntent, compilePreparedIntent, referenceLabels, type GenerationPreparer } from '../packages/generation/preparation.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import { GenerationService } from '../packages/generation/service.ts'
import { Store } from '../packages/core/store.ts'
import { createGenerationProject } from '../packages/generation/project.ts'
import type { GenerationBackend, GenerationInput } from '../packages/generation/backend.ts'
const roots:string[]=[]
afterEach(()=>{for(const root of roots.splice(0))rmSync(root,{recursive:true,force:true})})
const directory=()=>{const root=mkdtempSync(join(tmpdir(),'too-ai-'));roots.push(root);return root}
const plan={subject_definitions:'<Subject 1> is the blue pattern in <Picture 1>.',summary:'[reference generation] Preserve the pattern.',references:[{id:'Picture 1',retention:'<Subject 1>: fully_preserved - blue curved lines.'}],detailed_description:'The blue pattern moves slowly.',overall_soundscape:'Silence.',non_diegetic_music:'None.'}
it('aligns first/last picture numbers with native H3 ordering and uses the base prompt format',()=>{
 const input:GenerationInput={projectId:randomUUID(),nodeId:randomUUID(),variant:'fl2va',prompt:'渐变',durationSeconds:4,aspectRatio:'16:9',seed:1,references:[{kind:'image',assetId:randomUUID(),path:'last.png',role:'last-frame'},{kind:'image',assetId:randomUUID(),path:'first.png',role:'first-frame'}]}
 expect(referenceLabels(input).map(item=>[item.id,item.reference.path])).toEqual([['Picture 1','first.png'],['Picture 2','last.png']])
 const compiled=compilePreparedIntent({...plan,references:[...plan.references,{id:'Picture 2',retention:'Ending frame'}]},input)
 expect(compiled).toContain('Picture 2 (from Shot 1) aligns with the 4.46-second');expect(compiled).toContain('integrated_multimodal_description:');expect(compiled).not.toContain('retention_analysis:')
 expect(compilePreparedIntent({...plan,subject_definitions:'A landscape',references:[]},{...input,references:[]})).toMatch(/^integrated_multimodal_description:/)
})
it('cancels a queued request without releasing a still-active GPU lease',async()=>{
 const resources=new InferenceResources(),events:string[]=[]
 resources.register('qwen',async()=>{events.push('unload')})
 let release!:()=>void
 const first=resources.run('qwen',new AbortController().signal,async()=>{events.push('first');await new Promise<void>(resolve=>release=resolve)})
 await vi.waitFor(()=>expect(events).toEqual(['first']))
 const controller=new AbortController(),second=resources.run('h3',controller.signal,async()=>events.push('cancelled task ran'))
 controller.abort();await expect(second).rejects.toBeDefined()
 const third=resources.run('h3',new AbortController().signal,async()=>events.push('third'))
 await new Promise(resolve=>setTimeout(resolve,10));expect(events).toEqual(['first'])
 release();await Promise.all([first,third]);expect(events).toEqual(['first','unload','third'])
})
it('caches by actual media contents and intent while preserving the original request',async()=>{
 const root=directory(),path=join(root,'ref.png');writeFileSync(path,'first-image')
 const complete=vi.fn(async()=>plan)
 const ai={model:'local-qwen',digest:'a'.repeat(64),structured:complete} as unknown as Pick<LocalAIService,'model'|'digest'|'structured'>
 const preparer=new H3IntentPreparer(join(root,'cache'),ai,async()=>({images:['local-image-data'],description:'image'}))
 const input:GenerationInput={projectId:randomUUID(),nodeId:randomUUID(),variant:'ref2va',prompt:'参考这张图',durationSeconds:4,aspectRatio:'16:9',seed:1,references:[{kind:'image',assetId:randomUUID(),path,role:'reference'}]}
 const original=structuredClone(input),signal=new AbortController().signal
 const first=await preparer.prepare(input,signal,()=>{}),cached=await preparer.prepare({...input,seed:2},signal,()=>{})
 expect(cached.cached).toBe(true);expect(cached.key).toBe(first.key);expect(complete).toHaveBeenCalledTimes(1);expect(input).toEqual(original)
 writeFileSync(path,'different-image');expect((await preparer.prepare(input,signal,()=>{})).key).not.toBe(first.key)
 await preparer.prepare({...input,prompt:'保留图案，变成红色'},signal,()=>{});expect(complete).toHaveBeenCalledTimes(3)
 expect(()=>validateIntent({...plan,references:[]},['Picture 1'])).toThrow()
 expect(()=>validateIntent({...plan,detailed_description:'Use <Picture 2>'},['Picture 1'])).toThrow()
})
it('stores raw and executed descriptions separately, and never starts H3 after preparation failure',async()=>{
 const root=directory(),store=new Store(root),output=join(root,'result.mp4');writeFileSync(output,'test result')
 const run=vi.fn(async()=>({path:output}))
 const backend:GenerationBackend={async status(){return{status:'ready',label:'test',detail:'test',endpoint:'http://127.0.0.1:8189',packages:[{id:'test',name:'test',version:'1',model:'MiniMax-H3',variants:['fl2va'],active:true}]}},async activate(){return this.status()},run,async close(){}}
 const record={version:'test',model:'local-qwen',digest:'a'.repeat(64),prompt:'Prepared local instructions',key:'b'.repeat(64),cached:false,durationMs:1}
 const prepare=vi.fn<GenerationPreparer['prepare']>(async()=>record)
 const service=new GenerationService(store,backend,()=>{},path=>store.importFile(path,async()=>({width:16,height:16,durationMs:4000,thumbnail:Buffer.from('test')}),'generated'),()=>{},undefined,undefined,{prepare})
 try{
  const project=createGenerationProject(),node=project.nodes.find(node=>node.kind==='h3-generate')!;node.prompt='用户原文';const job=await service.submit(project,node.id)
  await vi.waitFor(()=>expect(store.generationJobs().find(item=>item.id===job.id)?.state).toBe('succeeded'))
  expect(store.generationJobs()[0].input?.prompt).toContain('用户原文');expect(store.generationJobs()[0].preparation?.prompt).toBe(record.prompt)
  expect((run.mock.calls[0] as unknown as [string,GenerationInput])[1].prompt).toBe(record.prompt)
  prepare.mockRejectedValueOnce(new Error('本地理解失败'));const failed=await service.submit(project,node.id)
  await vi.waitFor(()=>expect(store.generationJobs().find(item=>item.id===failed.id)?.state).toBe('failed'));expect(run).toHaveBeenCalledTimes(1)
 }finally{await service.close();store.close()}
})
