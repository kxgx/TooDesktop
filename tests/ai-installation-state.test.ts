import {afterEach,expect,it,vi} from 'vitest'
import {mkdtempSync,rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {LocalAIService} from '../packages/ai/service.ts'
import {InferenceResources} from '../packages/ai/resources.ts'
import {LocalModelRuntime} from '../packages/integrations/local-model.ts'
const roots:string[]=[]
afterEach(()=>{for(const root of roots.splice(0))rmSync(root,{recursive:true,force:true})})
const create=()=>{const root=mkdtempSync(join(tmpdir(),'too-install-'));roots.push(root);const runtime=new LocalModelRuntime(root);vi.spyOn(runtime,'stop').mockResolvedValue();return new LocalAIService(root,runtime,new InferenceResources(),()=>{},()=>{})}
it('acknowledges install immediately, deduplicates repeated clicks and waits for cancel cleanup before retry',async()=>{
 const ai=create();let release!:()=>void,calls=0,aborted=false
 vi.spyOn(ai.installation,'ensure').mockImplementation(async(progress,signal)=>{calls++;progress('正在连接下载源',0,100);await new Promise<void>((_resolve,reject)=>{release=()=>reject(signal.reason);signal.addEventListener('abort',()=>{aborted=true},{once:true})})})
 try{
  expect(ai.install().state).toBe('installing');ai.install();await vi.waitFor(()=>expect(calls).toBe(1))
  const cancel=ai.cancelInstall();expect(ai.snapshot().stopping).toBe(true);expect(aborted).toBe(true);ai.install();expect(calls).toBe(1)
  release();await cancel;expect(ai.snapshot().state).toBe('missing');expect(ai.snapshot().stopping).toBe(false)
  vi.mocked(ai.installation.ensure).mockResolvedValue();ai.install();await vi.waitFor(()=>expect(ai.snapshot().state).toBe('ready'))
 }finally{release?.();await ai.close()}
})
it('shares an automatic installation with the download button and reports its stages to the waiting task',async()=>{
 const ai=create(),controller=new AbortController();let entered=false
 vi.spyOn(ai.installation,'ensure').mockImplementation(async(progress,signal)=>{entered=true;progress('正在下载测试模型',12,100);await new Promise<void>((_resolve,reject)=>signal.addEventListener('abort',()=>reject(signal.reason),{once:true}))})
 const stages:string[]=[]
 const chat=ai.chat({messages:[{role:'user',content:'test'}],tools:[],maxTokens:100},controller.signal,()=>{},(stage,waiting)=>{if(waiting)stages.push(stage)})
 const rejected=expect(chat).rejects.toBeDefined()
 try{await vi.waitFor(()=>expect(entered).toBe(true));expect(ai.install().completedBytes).toBe(12);expect(ai.installation.ensure).toHaveBeenCalledTimes(1);expect(stages).toContain('正在下载测试模型');await ai.cancelInstall();await rejected;expect(ai.snapshot().state).toBe('missing');expect(ai.installation.ensure).toHaveBeenCalledTimes(1)}finally{controller.abort();await ai.close()}
})
