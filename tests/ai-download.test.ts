import {afterEach,expect,it} from 'vitest'
import {mkdtempSync,rmSync,readFileSync,writeFileSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {createHash} from 'node:crypto'
import {fileURLToPath} from 'node:url'
import {downloadExact,fileDigest,type DownloadProgress} from '../packages/ai/download.ts'
import {setCoreCommand} from '../packages/ai/core-bridge.ts'

const fixture=fileURLToPath(new URL('./fixtures/fake-too-core.mjs',import.meta.url))
const roots:string[]=[]
afterEach(()=>{for(const root of roots.splice(0))rmSync(root,{recursive:true,force:true})})
const path=()=>{const root=mkdtempSync(join(tmpdir(),'too-download-'));roots.push(root);return join(root,'model.bin')}
const fake=(behavior:Record<string,unknown>)=>setCoreCommand(process.execPath,[fixture,JSON.stringify(behavior)])
const data=Buffer.from('pinned model bytes'),item={urls:['https://mirror.example/model?private=excluded','https://official.example/model'],bytes:data.length,sha256:createHash('sha256').update(data).digest('hex'),name:'测试模型'}
const signal=()=>new AbortController().signal
const failed=async(pending:Promise<unknown>)=>{try{await pending}catch(error){return error as Error&{code?:string}}throw Error('expected to fail')}

it('refuses sources that are not credential-free HTTPS before touching the core',async()=>{
 setCoreCommand(join(path(),'missing-too-core.exe'))
 await expect(downloadExact(path(),{...item,urls:['http://official.example/model']},()=>{},signal())).rejects.toThrow('下载源必须是无凭据的HTTPS地址')
 await expect(downloadExact(path(),{...item,urls:['https://user:secret@example.com/model']},()=>{},signal())).rejects.toThrow('下载源必须是无凭据的HTTPS地址')
 await expect(downloadExact(path(),{...item,urls:[]},()=>{},signal())).rejects.toThrow('下载源必须是无凭据的HTTPS地址')
})
it('hands the transfer to too-core and keeps the progress callback and diagnostics record',async()=>{
 const output=path(),progress:DownloadProgress[]=[],records:Record<string,unknown>[]=[]
 fake({writeOut:data.toString(),progress:[{phase:'downloading',completedBytes:data.length,totalBytes:data.length,bytesPerSecond:10},{phase:'verifying',completedBytes:data.length,totalBytes:data.length,bytesPerSecond:0}]})
 await downloadExact(output,item,p=>progress.push(p),signal(),{record:r=>records.push(r)})
 expect(readFileSync(output)).toEqual(data)
 expect(progress[0].phase).toBe('connecting');expect(progress.at(-1)?.phase).toBe('verifying');expect(progress.at(-1)?.completedBytes).toBe(data.length)
 expect(progress.every(p=>p.file==='测试模型'&&p.source==='mirror.example'&&p.totalBytes===data.length)).toBe(true)
 expect(records[0]).toEqual({event:'connect',file:'测试模型',source:'mirror.example',attempt:1,offset:0,totalBytes:item.bytes})
 expect(JSON.stringify(records)).not.toContain('private')
})
it('passes the core message through and records only source/error metadata',async()=>{
 const records:Record<string,unknown>[]=[]
 fake({error:{code:'CONNECT_TIMEOUT',message:'网络连接超时，请稍后重试'}})
 const error=await failed(downloadExact(path(),item,()=>{},signal(),{record:r=>records.push(r)}))
 expect(error.message).toBe('网络连接超时，请稍后重试');expect(error.code).toBe('CONNECT_TIMEOUT')
 expect(records.at(-1)).toEqual({event:'failed',file:'测试模型',source:'mirror.example',attempt:1,offset:0,totalBytes:item.bytes,code:'CONNECT_TIMEOUT'})
 expect(JSON.stringify(records)).not.toContain('private')
})
it('maps proxy, connect/idle timeouts and retries onto the core parameters',async()=>{
 const output=path(),argvFile=output+'.argv.json'
 fake({argvFile,writeOut:data.toString()})
 await downloadExact(output,item,()=>{},signal(),{proxy:'http://127.0.0.1:7890',connectTimeoutMs:20_500,idleTimeoutMs:45_000,attemptsPerSource:2})
 const args=JSON.parse(readFileSync(argvFile,'utf8')) as string[]
 expect(args[args.indexOf('--proxy')+1]).toBe('http://127.0.0.1:7890')
 expect(args[args.indexOf('--timeout-secs')+1]).toBe('21')
 expect(args[args.indexOf('--idle-timeout-secs')+1]).toBe('45')
 expect(args[args.indexOf('--attempts')+1]).toBe('2')
})
it('cancelling kills the transfer and keeps the downloaded part for the next attempt',async()=>{
 const output=path()
 fake({hang:true,partialBytes:5,progress:[{phase:'downloading',completedBytes:5,totalBytes:data.length,bytesPerSecond:1}]})
 const controller=new AbortController();let downloaded!:()=>void
 const progressed=new Promise<void>(resolve=>{downloaded=resolve})
 const pending=downloadExact(output,item,p=>{if(p.phase==='downloading')downloaded()},controller.signal)
 await progressed;controller.abort(new Error('paused'))
 await expect(pending).rejects.toThrow('paused')
 expect(readFileSync(output+'.partial','utf8')).toHaveLength(5)
})
it('fileDigest still hashes a file for callers that verify one by hand',async()=>{
 const root=mkdtempSync(join(tmpdir(),'too-digest-'));roots.push(root)
 const file=join(root,'f.bin');writeFileSync(file,data)
 expect(await fileDigest(file,signal())).toBe(item.sha256)
})
