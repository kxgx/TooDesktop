import {createReadStream,statSync} from 'node:fs'
import {join} from 'node:path'
import {Readable} from 'node:stream'
import {visibleCharacterOutfitIds} from '../../../packages/core/character-catalog.ts'
import {rpsClips} from '../../../packages/contracts/rps.ts'
const allowed=new Set(visibleCharacterOutfitIds.flatMap(id=>rpsClips.map(key=>id+'/'+key+'.mp4')))
/** The same allowlist for the desktop host process (docs/contracts/desktop-host-v1.md). */
export function rpsMediaFile(directory:string,href:string){const url=new URL(href),file=url.pathname.slice(1);return url.protocol==='too-rps:'&&url.hostname==='media'&&allowed.has(file)?join(directory,file):undefined}
export function rpsMediaHandler(directory:string){return async(request:Request):Promise<Response>=>{
 try{
  const url=new URL(request.url),file=url.pathname.slice(1)
  if(url.hostname!=='media'||!allowed.has(file)||!['GET','HEAD'].includes(request.method))return new Response('',{status:404})
  const path=join(directory,file),size=statSync(path).size,headers=new Headers({'Content-Type':'video/mp4','Accept-Ranges':'bytes','Cache-Control':'private, max-age=3600','Access-Control-Allow-Origin':'*'})
  const range=request.headers.get('range');let start=0,end=size-1,status=200
  if(range){const match=/^bytes=(\d+)-(\d*)$/.exec(range);if(!match)return new Response('',{status:416});start=Number(match[1]);end=match[2]?Math.min(end,Number(match[2])):end;if(!Number.isSafeInteger(start)||!Number.isSafeInteger(end)||start<0||start>end||start>=size)return new Response('',{status:416,headers:{'Content-Range':`bytes */${size}`}});status=206;headers.set('Content-Range',`bytes ${start}-${end}/${size}`)}
  headers.set('Content-Length',String(end-start+1));return new Response(request.method==='HEAD'?null:Readable.toWeb(createReadStream(path,{start,end})) as ReadableStream,{status,headers})
 }catch{return new Response('',{status:404})}
}}
