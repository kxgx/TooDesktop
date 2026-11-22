import {createHash,randomInt,randomUUID} from 'node:crypto'
import {readFileSync} from 'node:fs'
import {join} from 'node:path'
import {z} from 'zod'
import {AppError} from './store.ts'
import {outfitForItem,tulingStageOutfit,visibleCharacterOutfits} from './character-catalog.ts'
import {rpsClips} from '../contracts/rps.ts'
import {rpsMinimumPlayMs} from './rps-playback.ts'
import type {DesktopPlayback} from './desktop-playback.ts'
import type {EventCoordinator} from '../events/coordinator.ts'
import type {Command,EventDraft,RpsClip,RpsMedia,RpsMove,RpsOutcome,RpsState,Settings,WallpaperDisplay} from '../contracts/index.ts'

const moves:RpsMove[]=['rock','scissors','paper']
const catalogSchema=z.object({version:z.literal(2),template:z.literal(false),source:z.string(),revision:z.number().int().positive(),media:z.array(z.object({key:z.enum(rpsClips),outfitId:z.string(),id:z.string().uuid(),file:z.string(),name:z.string(),cell:z.string(),bytes:z.number().int().positive(),sha256:z.string().regex(/^[a-f0-9]{64}$/),width:z.number().int().positive(),height:z.number().int().positive(),durationMs:z.number().int().positive(),entryMs:z.number().int().nonnegative(),idleMs:z.number().int().nonnegative(),subtitles:z.array(z.object({startMs:z.number().int().nonnegative(),endMs:z.number().int().positive(),text:z.string().min(1).max(80)}).strict())}).strict()).length(140)}).strict()
export function loadRpsCatalog(directory:string):RpsMedia[]{
 const catalog=catalogSchema.parse(JSON.parse(readFileSync(join(directory,'catalog.json'),'utf8')))
 if(new Set(catalog.media.map(m=>m.id)).size!==140||new Set(catalog.media.map(m=>m.file)).size!==140)throw Error('猜拳视频目录重复')
 for(const m of catalog.media){if(m.key==='idle'&&m.subtitles.length||m.key!=='idle'&&!m.subtitles.length||m.subtitles.some((c,i)=>c.startMs>=c.endMs||c.endMs>m.durationMs||i>0&&c.startMs<m.subtitles[i-1].endMs))throw Error('猜拳字幕时间轴无效：'+m.file)}
 for(const outfit of visibleCharacterOutfits){const group=catalog.media.filter(m=>m.outfitId===outfit.id),idle=group.find(m=>m.key==='idle');if(group.length!==10||new Set(group.map(m=>m.key)).size!==10||!idle||group.some(m=>m.entryMs>=m.durationMs||m.idleMs>=idle.durationMs))throw Error('猜拳装扮视频不完整：'+outfit.name)}
 return catalog.media.map(m=>{if(!visibleCharacterOutfits.some(o=>o.id===m.outfitId)||m.file!==m.outfitId+'/'+m.key+'.mp4')throw Error('猜拳视频路径无效');const bytes=readFileSync(join(directory,m.file));if(bytes.length!==m.bytes||createHash('sha256').update(bytes).digest('hex')!==m.sha256)throw Error('猜拳视频校验失败：'+m.file);return{id:m.id,name:m.key,kind:'video',outfitId:m.outfitId,entryMs:m.entryMs,idleMs:m.idleMs,createdAt:'2026-10-23T00:00:00.000Z',bytes:m.bytes,width:m.width,height:m.height,durationMs:m.durationMs,subtitles:m.subtitles,url:'too-rps://media/'+m.file,thumbnail:'',source:'sample'}})
}
export function rpsOutcome(player:RpsMove,opponent:RpsMove):RpsOutcome{return player===opponent?'tie':moves[(moves.indexOf(player)+1)%3]===opponent?'win':'lose'}
export function rpsClip(player:RpsMove,opponent:RpsMove):RpsClip{const outcome=rpsOutcome(player,opponent);return `${opponent}-${outcome==='tie'?'tie':outcome==='win'?'lose':'win'}`}
const empty=():RpsState=>({available:true,phase:'idle',sessionId:null,roundId:null,round:0,score:{player:0,tuling:0,ties:0},clip:'idle'})
export const rpsActive=(s?:RpsState)=>!!s&&['preparing','choosing','playing','result','stopping'].includes(s.phase)
type Options={media:RpsMedia[];desktop:DesktopPlayback;events:EventCoordinator;displays:()=>WallpaperDisplay[];settings:(paused:boolean,volume:number)=>Promise<void>;changed:()=>void;report:(message:string,error?:unknown)=>void;presented?:()=>void;ready?:()=>boolean;now?:()=>number;random?:()=>RpsMove}
// Owns game rounds only. Native session, emergency exit and cleanup remain in EventCoordinator;
// daily queue/elapsed time remain in DesktopPlayback. No assistant/model or asset-library writes.
export class RpsGame{
 private state=empty();private secret?:RpsMove;private result?:{opponent:RpsMove;outcome:RpsOutcome};private selectedAt=0;private generation=0;private starting?:Promise<void>;private stopping?:Promise<void>;private restoreSettings?:Settings;private releaseClock?:()=>void;private restoring?:Promise<void>;private closed=false;private timer:NodeJS.Timeout
 constructor(private o:Options){this.timer=setInterval(()=>{if(rpsActive(this.state)&&!this.starting&&!this.stopping&&!this.o.events.busy)void this.stop(undefined,this.o.events.state.error).catch(error=>this.o.report('猜拳恢复失败',error))},250)}
 get active(){return rpsActive(this.state)||!!this.restoreSettings}
 private get media(){return this.o.media.filter(a=>a.outfitId===this.state.outfitId)}
 snapshot():RpsState{return {...structuredClone(this.state),available:this.o.ready?.()??true}}
 private publish(){this.o.events.rpsState(this.snapshot());this.o.changed()}
 private now(){return this.o.now?.()??performance.now()}
 private check(sessionId:string,roundId?:string){if(!this.active||this.state.sessionId!==sessionId||roundId!==undefined&&this.state.roundId!==roundId)throw new AppError('rps_expired','这局已经结束，请使用当前游戏面板')}
 private nextRound(){this.secret=this.o.random?.()??moves[randomInt(moves.length)];this.result=undefined;this.state={...this.state,phase:'choosing',round:this.state.round+1,roundId:randomUUID(),clip:'idle',player:undefined,opponent:undefined,outcome:undefined};this.publish()}
 async start(){
  if(this.closed||this.active||this.o.events.busy||this.o.desktop.busy)throw new AppError('busy','请先结束当前桌面操作')
  if(this.o.ready&&!this.o.ready())throw new AppError('rps_not_ready','桌面正在准备，请稍后再开始猜拳')
  const desktop=this.o.desktop.snapshot(),p=desktop.profiles.tuling,current=p.current
  const outfitId=current?.kind==='asset'?outfitForItem(desktop,current,[]):undefined,outfit=tulingStageOutfit(outfitId)
  if(desktop.activeMode!=='tuling'||!outfit)throw new AppError('outfit_missing','请先将一套图零零装扮设为桌面')
  const media=this.o.media.filter(a=>a.outfitId===outfit.id)
  if(media.length!==10||rpsClips.some(key=>!media.some(a=>a.name===key)))throw new AppError('rps_unavailable','这套装扮的猜拳视频尚未就绪')
  const displays=this.o.displays(),display=displays.find(d=>d.id===p.settings.wallpaperDisplayId)||displays.find(d=>d.primary)||displays[0]
  if(!display)throw new AppError('display_missing','没有可用显示器')
  const epoch=++this.generation;this.state={...empty(),phase:'preparing',sessionId:randomUUID(),outfitId:outfit.id,outfitName:outfit.name};this.restoreSettings={...p.settings};this.releaseClock=this.o.desktop.holdAmbient();this.publish()
  const operation=(async()=>{try{
   await this.o.settings(true,0);if(epoch!==this.generation)throw new DOMException('Cancelled','AbortError')
   const asset=media.find(a=>a.name==='idle')!;if(!asset)throw Error('猜拳待机视频不可用')
   const spec:EventDraft={id:randomUUID(),name:outfit.name+' · 和图零零猜拳',assetId:asset.id,muted:true,durationMs:8*60*60*1000,fit:'contain',actions:[]}
   await this.o.events.trigger({spec,revisionId:randomUUID(),revision:1,publishedAt:new Date().toISOString()},asset,false,media,{game:{displayId:display.id,state:this.snapshot(),media,volume:p.settings.volume}})
   if(epoch!==this.generation){if(this.o.events.state.kind==='rps')await this.o.events.cancel();return}
   if(!this.o.events.busy||this.o.events.state.phase!=='running')throw Error('猜拳桌面面板未能启动')
   this.nextRound();this.o.presented?.()
  }catch(error){let failure=error;try{await this.restore()}catch(restoreError){failure=restoreError;this.o.report('猜拳准备失败后的桌面恢复失败',restoreError)}if(epoch===this.generation){this.state={...this.state,phase:'failed',error:failure instanceof Error?failure.message:String(failure)};this.o.report('猜拳游戏未能启动',failure);this.publish();throw failure}}
  })();this.starting=operation;try{await operation}finally{if(this.starting===operation)this.starting=undefined}
 }
 choose(sessionId:string,roundId:string,move:RpsMove){this.check(sessionId,roundId);if(this.state.phase!=='choosing')throw new AppError('rps_locked','已经出拳了，等这局结束再来');const opponent=this.secret!;this.result={opponent,outcome:rpsOutcome(move,opponent)};this.selectedAt=this.now();this.state={...this.state,phase:'playing',player:move,clip:rpsClip(move,opponent)};this.publish()}
 complete(sessionId:string,roundId:string){this.check(sessionId,roundId);if(this.state.phase==='result')return;if(this.state.phase!=='playing'||!this.result)throw new AppError('rps_locked','还没有出拳');const minimum=rpsMinimumPlayMs(this.state.clip,this.media);if(this.now()-this.selectedAt<minimum)throw new AppError('rps_early','请等图零零出拳结束');const {opponent,outcome}=this.result,score={...this.state.score};if(outcome==='win')score.player++;else if(outcome==='lose')score.tuling++;else score.ties++;this.state={...this.state,phase:'result',opponent,outcome,score};this.publish()}
 again(sessionId:string,roundId:string){this.check(sessionId,roundId);if(this.state.phase!=='result')throw new AppError('rps_locked','请等这局结束');this.nextRound()}
 private async restore(){if(this.restoring)return this.restoring;const settings=this.restoreSettings;if(!settings){this.releaseClock?.();this.releaseClock=undefined;return}const work=(async()=>{await this.o.settings(settings.paused,settings.volume);this.restoreSettings=undefined;this.releaseClock?.();this.releaseClock=undefined})();this.restoring=work;try{await work}finally{if(this.restoring===work)this.restoring=undefined}}
 async stop(sessionId?:string,error?:string){
  if(sessionId)this.check(sessionId);if(this.stopping)return this.stopping;if(!this.active&&!this.restoreSettings)return
  this.generation++;this.state={...this.state,phase:'stopping'};this.publish()
  const work=(async()=>{try{if(this.o.events.state.kind==='rps')await this.o.events.cancel();await this.starting?.catch(()=>{});await this.restore();this.secret=undefined;this.result=undefined;this.state=error?{...this.state,phase:'failed',error}:empty();this.publish()}catch(e){this.state={...this.state,phase:'failed',error:'游戏桌面恢复失败，请复制诊断'};this.o.report(this.state.error!,e);this.publish();throw e}})();this.stopping=work;try{await work}finally{this.stopping=undefined}
 }
 async command(command:Extract<Command,{type:`rps.${string}`}>){switch(command.type){case'rps.status':return this.snapshot();case'rps.start':await this.start();return this.snapshot();case'rps.choose':this.choose(command.sessionId,command.roundId,command.move);break;case'rps.complete':this.complete(command.sessionId,command.roundId);break;case'rps.again':this.again(command.sessionId,command.roundId);break;case'rps.stop':await this.stop(command.sessionId);break}return this.snapshot()}
 async close(){this.closed=true;clearInterval(this.timer);try{await this.stop()}catch(error){this.o.report('退出时猜拳桌面恢复失败',error)}finally{this.releaseClock?.();this.releaseClock=undefined;this.restoreSettings=undefined}}
}
