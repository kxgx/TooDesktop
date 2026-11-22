import {createHash} from 'node:crypto'
import {createReadStream,createWriteStream,existsSync,mkdirSync,statSync} from 'node:fs'
import {rename,rm,statfs} from 'node:fs/promises'
import {dirname,basename} from 'node:path'
import {Readable} from 'node:stream'
import {pipeline} from 'node:stream/promises'

export type DownloadProgress={phase:'connecting'|'downloading'|'retrying'|'verifying';file:string;source:string;attempt:number;completedBytes:number;totalBytes:number;bytesPerSecond:number}
export type DownloadOptions={fetch?:typeof fetch;connectTimeoutMs?:number;idleTimeoutMs?:number;attemptsPerSource?:number;record?:(details:Record<string,unknown>)=>void}
export async function fileDigest(path:string,signal:AbortSignal){signal.throwIfAborted();const hash=createHash('sha256');for await(const chunk of createReadStream(path,{signal}))hash.update(chunk);return hash.digest('hex')}
class TransferError extends Error{constructor(readonly code:string,readonly httpStatus?:number){super(code)}}
function networkCode(error:unknown):string {if(error instanceof TransferError)return error.code;const e=error as {code?:string;cause?:{code?:string}};const code=e?.cause?.code||e?.code;return code&&/^[A-Z_0-9]{1,70}$/.test(code)?code:'NETWORK_ERROR'}

// Only public, pinned artifacts. Preserve verified identity across retries/mirrors.
export async function downloadExact(path:string,item:{urls:string[];bytes:number;sha256:string;name?:string},progress:(value:DownloadProgress)=>void,signal:AbortSignal,options:DownloadOptions={}){
 const file=item.name||basename(path),partial=path+'.partial',urls=[...new Set(item.urls)];if(!urls.length||urls.some(url=>{const u=new URL(url);return u.protocol!=='https:'||!!u.username||!!u.password}))throw Error('下载源必须是无凭据的HTTPS地址')
 mkdirSync(dirname(path),{recursive:true});let source=new URL(urls[0]).hostname,attempt=0,offset=existsSync(partial)?statSync(partial).size:0
 const report=(phase:DownloadProgress['phase'],completedBytes=offset,bytesPerSecond=0)=>progress({phase,file,source,attempt,completedBytes,totalBytes:item.bytes,bytesPerSecond})
 signal.throwIfAborted();report('verifying',0)
 if(existsSync(path)&&statSync(path).size===item.bytes&&await fileDigest(path,signal)===item.sha256){report('verifying',item.bytes);return}
 if(offset>item.bytes){await rm(partial);offset=0}
 if(offset===item.bytes){report('verifying');if(await fileDigest(partial,signal)===item.sha256){await rename(partial,path);return}await rm(partial);offset=0}
 const disk=await statfs(dirname(path));if(disk.bavail*disk.bsize<item.bytes-offset+512*1024**2)throw Error('本地模型所在磁盘空间不足')
 let lastCode='NETWORK_ERROR';const attempts=urls.length*(options.attemptsPerSource??2)
 for(let failure=0;failure<attempts;failure++){
  signal.throwIfAborted();const url=urls[failure%urls.length];source=new URL(url).hostname;attempt=failure+1
  report(failure?'retrying':'connecting');options.record?.({event:'connect',file,source,attempt,offset,totalBytes:item.bytes})
  try{
   while(offset<item.bytes){
    signal.throwIfAborted();const transfer=new AbortController(),combined=AbortSignal.any([signal,transfer.signal]);let timer:ReturnType<typeof setTimeout>|undefined,response:Response|undefined
    const arm=(ms:number,code:string)=>{clearTimeout(timer);timer=setTimeout(()=>transfer.abort(new TransferError(code)),ms)}
    arm(options.connectTimeoutMs??20000,'CONNECT_TIMEOUT')
    try{
     report('connecting');response=await (options.fetch||fetch)(url,{headers:{Range:`bytes=${offset}-`,'Accept-Encoding':'identity'},credentials:'omit',signal:combined})
     if(!response.ok||!response.body)throw new TransferError('HTTP_ERROR',response.status)
     if(new URL(response.url||url).protocol!=='https:')throw new TransferError('INSECURE_REDIRECT')
     if(/text\/html|application\/json/i.test(response.headers.get('content-type')||''))throw new TransferError('INVALID_CONTENT')
     let expectedEnd=item.bytes-1
     if(response.status===206){const range=/^bytes (\d+)-(\d+)\/(\d+)$/.exec(response.headers.get('content-range')||'');if(!range||Number(range[1])!==offset||Number(range[3])!==item.bytes||Number(range[2])<offset||Number(range[2])>=item.bytes)throw new TransferError('INVALID_RANGE');expectedEnd=Number(range[2])}
     else if(response.status===200){const length=response.headers.get('content-length');if(length!==null&&Number(length)!==item.bytes)throw new TransferError('INVALID_LENGTH');offset=0}
     else throw new TransferError('INVALID_STATUS',response.status)
     arm(options.idleTimeoutMs??45000,'IDLE_TIMEOUT');const started=Date.now(),initial=offset;let last=0
     const stream=Readable.fromWeb(response.body as never)
     stream.on('data',chunk=>{offset+=chunk.length;arm(options.idleTimeoutMs??45000,'IDLE_TIMEOUT');if(offset>expectedEnd+1)stream.destroy(new TransferError('OVERSIZE'));if(Date.now()-last>=500){last=Date.now();report('downloading',offset,(offset-initial)*1000/Math.max(1,Date.now()-started))}})
     await pipeline(stream,createWriteStream(partial,{flags:initial?'a':'w'}),{signal:combined})
     if(offset!==expectedEnd+1)throw new TransferError('TRUNCATED')
    }catch(error){if(signal.aborted)throw signal.reason;throw transfer.signal.aborted?transfer.signal.reason:error}
    finally{clearTimeout(timer);await response?.body?.cancel().catch(()=>{})}
   }
   report('verifying');if(await fileDigest(partial,signal)!==item.sha256){await rm(partial);offset=0;throw new TransferError('HASH_MISMATCH')}
   await rename(partial,path);report('verifying',item.bytes);return
  }catch(error){
   if(signal.aborted)throw signal.reason
   offset=existsSync(partial)?statSync(partial).size:0;lastCode=networkCode(error)
   options.record?.({event:'failed',file,source,attempt,offset,totalBytes:item.bytes,code:lastCode,...(error instanceof TransferError&&error.httpStatus?{httpStatus:error.httpStatus}:{})})
   if(failure+1<attempts){report('retrying');await new Promise<void>((resolve,reject)=>{const abort=()=>{clearTimeout(timer);reject(signal.reason)},timer=setTimeout(()=>{signal.removeEventListener('abort',abort);resolve()},Math.min(1000*attempt,3000));signal.addEventListener('abort',abort,{once:true});if(signal.aborted)abort()})}
  }
 }
 throw Error(`${file} 下载未完成（${source} / ${lastCode}）。已保留下载断点，请检查网络后点击继续下载，或复制诊断。`)
}
