import { createServer, type ServerResponse, type IncomingMessage } from 'node:http'
import { createReadStream } from 'node:fs'
import { stat } from 'node:fs/promises'
import { randomBytes, createHash } from 'node:crypto'
import { extname } from 'node:path'
import { AppError } from '../core/store.ts'
import type { WallpaperPlan } from './lively.ts'
import { outfitPlayerPage } from './outfit-player-page.ts'

type Client={slot:number;response:ServerResponse;version:number;prepared:number;index:number;media?:{time:number;paused:boolean;enginePaused:boolean;volume:number;muted:boolean;playing:number;width:number;height:number}}
type PlayerState={version:number;selection:number;selected:number[];paused:boolean;volume:number}
const mime:Record<string,string>={'.mp4':'video/mp4','.webm':'video/webm','.mov':'video/quicktime','.m4v':'video/mp4','.png':'image/png','.jpg':'image/jpeg','.jpeg':'image/jpeg','.webp':'image/webp','.gif':'image/gif','.bmp':'image/bmp','.avif':'image/avif'}

export async function outfitPlanKey(plan:WallpaperPlan){
  if(!plan.group)return undefined
  const files=await Promise.all(plan.group.media.map(async media=>{const info=await stat(media.path);if(!info.isFile()||!info.size)throw new AppError('invalid_media','装扮媒体文件不可用');return {...media,bytes:info.size,modified:info.mtimeMs}}))
  return createHash('sha256').update(JSON.stringify({group:plan.group.id,files,geometry:plan.group.geometry,layout:plan.layout,fit:plan.fit,monitors:plan.monitors,targets:plan.targets.map(t=>t.monitor??null)})).digest('hex')
}

// The URL is a random, ephemeral capability. Only this outfit's indexed media can be read;
// no paths, commands, application API or credentials are exposed to the wallpaper page.
export class OutfitPlayer {
  private clients=new Map<string,Client>()
  private listeners=new Set<()=>void>()
  private failure?:Error
  private mediaError?:string
  private closed=false
  private state:PlayerState={version:1,selection:1,selected:[],paused:false,volume:0}
  private server=createServer((request,response)=>{void this.request(request,response).catch(()=>{if(!response.headersSent)response.writeHead(500);response.end()})})
  private token=randomBytes(32).toString('hex')
  private origin=''
  private pageOrigins=new Set<string>()
  private deniedOrigins=new Set<string>()
  base=''
  readonly expected:number
  readonly expectedSlots:number[]
  constructor(readonly key:string,readonly plan:WallpaperPlan){
    if(!plan.group?.media.length)throw new AppError('invalid_media','装扮没有可用媒体')
    this.expected=plan.layout==='duplicate'?plan.monitors.length:plan.targets.length
    this.expectedSlots=plan.layout==='duplicate'?plan.monitors.map(()=>0):plan.targets.map((_,i)=>i)
    this.state.selected=this.indices(plan)
  }
  async start(){
    await new Promise<void>((resolve,reject)=>{this.server.once('error',reject);this.server.listen(0,'127.0.0.1',()=>{this.server.off('error',reject);resolve()})})
    const address=this.server.address();if(!address||typeof address==='string')throw new AppError('backend_unavailable','装扮播放器连接失败')
    this.origin=`http://127.0.0.1:${address.port}`;this.base=`${this.origin}/${this.token}`
  }
  page(slot:number){return outfitPlayerPage(this.base,slot,this.plan.group!.media.map(m=>m.kind),this.plan.fit)}
  allowLocalPage(directory:string){
    // Lively 2.2.1's public WebView2 local-page mapping uses SHA1(folder UTF8), first 8 bytes.
    const host=createHash('sha1').update(directory).digest('hex').slice(0,16)
    this.pageOrigins.add(`https://${host}.localhost`)
  }
  private indices(plan:WallpaperPlan){return plan.targets.map(target=>{const index=this.plan.group!.media.findIndex(m=>m.path===target.path);if(index<0)throw new AppError('invalid_media','当前视频不在已准备的装扮中');return index})}
  ready(){
    if(this.closed||this.failure||this.clients.size!==this.expected)return false
    const slots=[...this.clients.values()].map(c=>c.slot).sort().join(',')
    return slots===[...this.expectedSlots].sort().join(',')&&[...this.clients.values()].every(c=>c.version===this.state.version&&c.prepared===this.plan.group!.media.length&&c.index===this.state.selected[c.slot])
  }
  inspect(){return {expected:this.expected,version:this.state.version,selection:this.state.selection,mediaCount:this.plan.group!.media.length,ready:this.ready(),mediaError:this.mediaError,deniedOrigins:[...this.deniedOrigins],clients:[...this.clients.values()].map(({slot,version,prepared,index,media})=>({slot,version,prepared,index,media}))}}
  private notify(){for(const listener of this.listeners)listener()}
  private broadcast(){
    if(this.closed){this.notify();return}
    const audio=this.clients.values().next().value
    for(const c of this.clients.values())if(!c.response.writableEnded)c.response.write(`data: ${JSON.stringify({...this.state,audio:this.plan.layout!=='duplicate'||c===audio})}\n\n`)
    this.notify()
  }
  async select(plan:WallpaperPlan){this.state={...this.state,version:this.state.version+1,selection:this.state.selection+1,selected:this.indices(plan)};this.broadcast();await this.wait(45000,plan.signal)}
  async settings(paused:boolean,volume:number,force=false){
    if(!force&&this.state.paused===paused&&this.state.volume===volume&&this.ready())return
    this.state={...this.state,version:this.state.version+1,paused,volume};this.broadcast();await this.wait()
  }
  wait(timeoutMs=45000,signal?:AbortSignal){
    return new Promise<void>((resolve,reject)=>{
      const done=(error?:Error)=>{clearTimeout(timer);this.listeners.delete(check);signal?.removeEventListener('abort',check);error?reject(error):resolve()}
      const check=()=>{if(this.closed||signal?.aborted)done(new AppError('closing','装扮播放器已关闭'));else if(this.failure)done(this.failure);else if(this.ready())done()}
      const timer=setTimeout(()=>done(new AppError('backend_unavailable','整套装扮的媒体尚未准备好，请重试')),timeoutMs)
      this.listeners.add(check);signal?.addEventListener('abort',check,{once:true});check()
    })
  }
  private async request(request:IncomingMessage,response:ServerResponse){
    const url=new URL(request.url||'/',this.origin),prefix=`/${this.token}/`
    if(request.headers.host!==new URL(this.origin).host||!url.pathname.startsWith(prefix)){response.writeHead(404).end();return}
    const origin=request.headers.origin
    if(origin&&origin!=='null'&&origin!==this.origin&&!this.pageOrigins.has(origin)){this.deniedOrigins.add(origin);response.writeHead(403).end();return}
    if(origin)response.setHeader('Access-Control-Allow-Origin',origin)
    response.setHeader('X-Content-Type-Options','nosniff')
    if(request.method==='OPTIONS'){
      response.writeHead(204,{'Access-Control-Allow-Methods':'GET, HEAD, POST','Access-Control-Allow-Headers':'Content-Type','Access-Control-Allow-Private-Network':'true','Access-Control-Max-Age':'600'}).end();return
    }
    const path=url.pathname.slice(prefix.length)
    if(request.method==='GET'&&path==='state'){
      const id=url.searchParams.get('client')||'',slot=Number(url.searchParams.get('slot'))
      if(!/^[a-f0-9-]{36}$/.test(id)||!this.expectedSlots.includes(slot)||this.clients.has(id)||this.clients.size>=this.expected){response.writeHead(403).end();return}
      response.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-store','Connection':'keep-alive'})
      const client:Client={slot,response,version:0,prepared:0,index:-1};this.clients.set(id,client)
      this.broadcast()
      response.on('close',()=>{if(this.clients.get(id)===client)this.clients.delete(id);this.broadcast()});return
    }
    if(request.method==='POST'&&(path==='ready'||path==='error')){
      if(request.headers['content-type']!=='application/json'){response.writeHead(415).end();return}
      let body='',bytes=0;for await(const chunk of request){bytes+=chunk.length;if(bytes>4096){response.writeHead(413).end();return}body+=chunk}
      let value:Record<string,unknown>;try{value=JSON.parse(body)}catch{response.writeHead(400).end();return}
      const client=this.clients.get(String(value.client));if(!client){response.writeHead(403).end();return}
      if(path==='error'){this.mediaError=typeof value.error==='string'&&/^[A-Za-z]{1,40}$/.test(value.error)?value.error:'media';this.failure=new AppError('invalid_media','装扮视频准备或播放失败，请检查媒体文件');this.notify()}
      else if(value.version===this.state.version&&value.prepared===this.plan.group!.media.length&&value.index===this.state.selected[client.slot]){
        client.version=value.version as number;client.prepared=value.prepared as number;client.index=value.index as number
        if(typeof value.time==='number'&&Number.isFinite(value.time)&&typeof value.paused==='boolean'&&typeof value.volume==='number'&&typeof value.width==='number'&&typeof value.height==='number')client.media={time:value.time,paused:value.paused,enginePaused:value.enginePaused===true,volume:value.volume,muted:value.muted===true,playing:typeof value.playing==='number'?value.playing:0,width:value.width,height:value.height}
        this.notify()
      }
      response.writeHead(204).end();return
    }
    const match=/^media\/(\d+)$/.exec(path),media=match?this.plan.group!.media[Number(match[1])]:undefined
    if(media&&(request.method==='GET'||request.method==='HEAD')){
      const size=(await stat(media.path)).size,range=request.headers.range
      let start=0,end=size-1,status=200
      if(range){const parts=/^bytes=(\d*)-(\d*)$/.exec(range);if(!parts||(!parts[1]&&!parts[2])){response.writeHead(416,{'Content-Range':`bytes */${size}`}).end();return}
        if(parts[1]){start=Number(parts[1]);end=parts[2]?Math.min(Number(parts[2]),end):end}else start=Math.max(0,size-Number(parts[2]))
        if(!Number.isSafeInteger(start)||!Number.isSafeInteger(end)||start>end||start>=size){response.writeHead(416,{'Content-Range':`bytes */${size}`}).end();return}status=206;response.setHeader('Content-Range',`bytes ${start}-${end}/${size}`)
      }
      response.writeHead(status,{'Content-Type':mime[extname(media.path).toLowerCase()]||'application/octet-stream','Content-Length':end-start+1,'Accept-Ranges':'bytes','Cache-Control':'private, max-age=86400, immutable'})
      if(request.method==='HEAD'){response.end();return}
      const stream=createReadStream(media.path,{start,end});stream.on('error',()=>response.destroy());response.on('close',()=>stream.destroy());stream.pipe(response);return
    }
    response.writeHead(404).end()
  }
  async close(){
    if(this.closed)return;this.closed=true;this.notify()
    for(const client of this.clients.values())client.response.end();this.clients.clear()
    this.server.closeAllConnections();await new Promise<void>(resolve=>this.server.close(()=>resolve()))
  }
}
