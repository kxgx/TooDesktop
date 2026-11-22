import {afterEach,expect,it} from 'vitest'
import {mkdtempSync,rmSync,readFileSync,writeFileSync,existsSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {createHash} from 'node:crypto'
import {downloadExact,type DownloadProgress} from '../packages/ai/download.ts'

const roots:string[]=[]
afterEach(()=>{for(const root of roots.splice(0))rmSync(root,{recursive:true,force:true})})
const path=()=>{const root=mkdtempSync(join(tmpdir(),'too-download-'));roots.push(root);return join(root,'model.bin')}
const data=Buffer.from('pinned model bytes'),item={urls:['https://mirror.example/model?private=excluded','https://official.example/model'],bytes:data.length,sha256:createHash('sha256').update(data).digest('hex'),name:'测试模型'}
const reply=(offset=0)=>new Response(data.subarray(offset),{status:206,headers:{'content-range':`bytes ${offset}-${data.length-1}/${data.length}`}})
const signal=()=>new AbortController().signal

it('reports connection before the first byte, falls back and records only source/error metadata',async()=>{
 const output=path(),progress:DownloadProgress[]=[],records:Record<string,unknown>[]=[],urls:string[]=[]
 await downloadExact(output,item,p=>progress.push(p),signal(),{attemptsPerSource:1,record:r=>records.push(r),fetch:async(url)=>{expect(progress.at(-1)?.phase).toBe('connecting');urls.push(String(url));if(urls.length===1)throw new TypeError('fetch failed',{cause:{code:'UND_ERR_CONNECT_TIMEOUT'}});return reply()}})
 expect(urls).toEqual(item.urls);expect(readFileSync(output)).toEqual(data);expect(records).toContainEqual(expect.objectContaining({event:'failed',source:'mirror.example',code:'UND_ERR_CONNECT_TIMEOUT'}));expect(JSON.stringify(records)).not.toContain('private');expect(progress.at(-1)?.completedBytes).toBe(data.length)
})
it('resumes an interrupted body from the on-disk offset and verifies the final bytes',async()=>{
 const output=path();let calls=0
 await downloadExact(output,item,()=>{},signal(),{attemptsPerSource:1,fetch:async(_url,init)=>{
  const range=(init?.headers as Record<string,string>).Range
  if(++calls===1){expect(range).toBe('bytes=0-');return new Response(new ReadableStream({start(c){c.enqueue(data.subarray(0,5));setTimeout(()=>c.error(Error('disconnected')),30)}}),{status:200})}
  expect(range).toBe('bytes=5-');return reply(5)
 }})
 expect(readFileSync(output)).toEqual(data);expect(existsSync(output+'.partial')).toBe(false)
})
it('restarts safely when a source ignores Range and rejects mismatched ranges and corrupt contents',async()=>{
 const output=path();writeFileSync(output+'.partial',data.subarray(0,5))
 await downloadExact(output,item,()=>{},signal(),{fetch:async()=>new Response(data,{headers:{'content-length':String(data.length)}})})
 expect(readFileSync(output)).toEqual(data)
 const malformed=path();writeFileSync(malformed+'.partial',data.subarray(0,5))
 await expect(downloadExact(malformed,{...item,urls:[item.urls[0]]},()=>{},signal(),{attemptsPerSource:1,fetch:async()=>reply(0)})).rejects.toThrow('INVALID_RANGE')
 expect(readFileSync(malformed+'.partial')).toEqual(data.subarray(0,5));expect(existsSync(malformed)).toBe(false)
 const corrupt=path()
 await expect(downloadExact(corrupt,{...item,urls:[item.urls[0]]},()=>{},signal(),{attemptsPerSource:1,fetch:async()=>new Response(Buffer.alloc(data.length))})).rejects.toThrow('HASH_MISMATCH')
 expect(existsSync(corrupt)).toBe(false);expect(existsSync(corrupt+'.partial')).toBe(false)
})
it('does not apply the connection deadline to a continuously progressing body',async()=>{
 const output=path();let timer:ReturnType<typeof setInterval>|undefined
 try{await downloadExact(output,{...item,urls:[item.urls[0]]},()=>{},signal(),{attemptsPerSource:1,connectTimeoutMs:10,idleTimeoutMs:200,fetch:async()=>new Response(new ReadableStream({start(c){let i=0;timer=setInterval(()=>{c.enqueue(data.subarray(i,i+1));if(++i===data.length){clearInterval(timer);c.close()}},15)},cancel(){clearInterval(timer)}}))});expect(readFileSync(output)).toEqual(data)}finally{clearInterval(timer)}
})
it('times out a stalled body, retains a resumable partial, and lets explicit cancel settle promptly',async()=>{
 const output=path(),one={...item,urls:[item.urls[0]]}
 const stalled=async()=>new Response(new ReadableStream({start(c){c.enqueue(data.subarray(0,5))}}))
 await expect(downloadExact(output,one,()=>{},signal(),{attemptsPerSource:1,idleTimeoutMs:40,fetch:stalled})).rejects.toThrow('IDLE_TIMEOUT')
 expect(readFileSync(output+'.partial')).toEqual(data.subarray(0,5))
 const controller=new AbortController();let entered=false
 const pending=downloadExact(output,one,p=>{if(p.phase==='connecting'&&p.attempt)entered=true},controller.signal,{fetch:async(_url,init)=>new Promise((_resolve,reject)=>{init?.signal?.addEventListener('abort',()=>reject(init.signal?.reason),{once:true})})})
 const rejected=expect(pending).rejects.toBeDefined()
 while(!entered)await new Promise(resolve=>setTimeout(resolve,5));controller.abort();await rejected
 await downloadExact(output,one,()=>{},signal(),{fetch:async(_url,init)=>{expect((init?.headers as Record<string,string>).Range).toBe('bytes=5-');return reply(5)}})
 expect(readFileSync(output)).toEqual(data)
})
