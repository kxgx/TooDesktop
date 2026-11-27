import {createHash} from 'node:crypto'
import {createReadStream,mkdirSync} from 'node:fs'
import {dirname,basename} from 'node:path'
import {coreDownload} from './core-bridge.ts'

export type DownloadProgress={phase:'connecting'|'downloading'|'retrying'|'verifying'|'moving';file:string;source:string;attempt:number;completedBytes:number;totalBytes:number;bytesPerSecond:number}
// 旧的 fetch 自定义传输已移除（迁移说明）：下载由 too-core 自带网络栈执行；代理与超时/重试语义由下面的字段保持。
export type DownloadOptions={proxy?:string;connectTimeoutMs?:number;idleTimeoutMs?:number;attemptsPerSource?:number;record?:(details:Record<string,unknown>)=>void}
export async function fileDigest(path:string,signal:AbortSignal){signal.throwIfAborted();const hash=createHash('sha256');for await(const chunk of createReadStream(path,{signal}))hash.update(chunk);return hash.digest('hex')}

// Only public, pinned artifacts. Resume, size/SHA-256 verification and mirror fallback live in too-core
// (native/too-core/README.md); this keeps the DownloadProgress and diagnostics hooks of the old JS transfer.
export async function downloadExact(path:string,item:{urls:string[];bytes:number;sha256:string;name?:string},progress:(value:DownloadProgress)=>void,signal:AbortSignal,options:DownloadOptions={}){
 const file=item.name||basename(path)
 if(!item.urls.length||item.urls.some(url=>{const u=new URL(url);return u.protocol!=='https:'||!!u.username||!!u.password}))throw Error('下载源必须是无凭据的HTTPS地址')
 const source=new URL(item.urls[0]).hostname
 mkdirSync(dirname(path),{recursive:true});signal.throwIfAborted()
 options.record?.({event:'connect',file,source,attempt:1,offset:0,totalBytes:item.bytes})
 try{await coreDownload(item,path,progress,signal,{proxy:options.proxy,timeoutSecs:options.connectTimeoutMs===undefined?undefined:Math.ceil(options.connectTimeoutMs/1000),idleTimeoutSecs:options.idleTimeoutMs===undefined?undefined:Math.ceil(options.idleTimeoutMs/1000),attempts:options.attemptsPerSource})}
 catch(error){options.record?.({event:'failed',file,source,attempt:1,offset:0,totalBytes:item.bytes,code:(error as {code?:string})?.code??'CORE_ERROR'});throw error}
}
