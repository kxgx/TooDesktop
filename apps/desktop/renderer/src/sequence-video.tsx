import { forwardRef, useEffect, useImperativeHandle, useRef, type CSSProperties } from 'react'
import type { Asset, EventDraft } from '../../../../packages/contracts/index.ts'
import { videoFrameAt, videoClips } from '../../../../packages/events/video.ts'

export interface SequenceVideoHandle { currentTime:number; duration:number; readyState:number; paused:boolean; play():Promise<void>; pause():void }
type Props={spec:EventDraft;assets:Asset[];volume?:number;style?:CSSProperties;className?:string;onWaiting?(waiting:boolean):void;onReady?():void;onPlay?():void;onPause?():void;onEnded?():void;onTime?(ms:number):void;onError?(message:string):void}
// One decoder, one global script clock. Source loading/seeking never advances actions.
export const SequenceVideo=forwardRef<SequenceVideoHandle,Props>(function SequenceVideo(props,ref){
  const element=useRef<HTMLVideoElement>(null), latest=useRef(props);latest.current=props
  useEffect(()=>{if(element.current)element.current.volume=Math.max(0,Math.min(100,props.volume??100))/100},[props.volume])
  const state=useRef({ms:0,playing:false,waiting:false,holding:false,gapAt:0,gapMs:0,sourceMs:0,clipId:'',url:'',disposed:false,ready:false,request:0})
  const control=useRef({seek(_ms:number){},tick(){},ready(){},stall(){}})
  function fail(message:string){const s=state.current;s.playing=false;latest.current.onWaiting?.(false);element.current?.pause();latest.current.onPause?.();latest.current.onError?.(message)}
  function resume(){const v=element.current,s=state.current,request=s.request;if(v&&s.playing&&!s.waiting&&!s.holding&&s.clipId)void v.play().catch(e=>{if(request===s.request&&s.playing&&!s.waiting&&!s.disposed)fail(String(e))})}
  function ready(){
    const v=element.current,s=state.current;if(!v||!s.waiting||v.readyState<1)return
    if(Math.abs(v.currentTime*1000-s.sourceMs)>35){if(!v.seeking)v.currentTime=s.sourceMs/1000;return}
    if(v.seeking||v.readyState<2)return
    s.waiting=false;s.gapAt=performance.now();s.gapMs=s.ms;v.style.visibility='visible';s.ready=true;latest.current.onWaiting?.(false);latest.current.onReady?.();resume()
  }
  function seek(ms:number){
    const v=element.current,s=state.current;if(!v)return
    s.ms=Math.max(0,Math.min(latest.current.spec.durationMs,ms));s.gapAt=performance.now();s.gapMs=s.ms
    s.request++;s.ready=false
    const at=videoFrameAt(latest.current.spec,s.ms);s.holding=!!at?.hold
    if(!at){s.clipId='';s.waiting=false;v.pause();v.style.visibility='hidden';s.ready=true;latest.current.onWaiting?.(false);latest.current.onReady?.();return}
    const asset=latest.current.assets.find(a=>a.id===at.clip.assetId)
    if(!asset){fail('视频素材缺失，请重新导入');return}
    s.clipId=at.clip.id;s.sourceMs=at.sourceMs;s.waiting=true;latest.current.onWaiting?.(true);v.pause();v.style.visibility='hidden'
    if(s.url!==asset.url){s.url=asset.url;v.src=asset.url;v.load()}else ready()
  }
  function end(){const s=state.current;s.ms=latest.current.spec.durationMs;s.playing=false;element.current?.pause();latest.current.onTime?.(s.ms);latest.current.onPause?.();latest.current.onEnded?.()}
  function tick(){
    const s=state.current,v=element.current;if(!v||!s.playing||s.waiting)return
    if(s.ms>=latest.current.spec.durationMs){end();return}
    if(!s.clipId||s.holding){
      const next=videoClips(latest.current.spec).find(c=>c.atMs>s.gapMs)?.atMs??latest.current.spec.durationMs
      s.ms=Math.min(next,s.gapMs+performance.now()-s.gapAt);latest.current.onTime?.(s.ms)
      if(s.ms>=next){if(next>=latest.current.spec.durationMs)end();else seek(next)}
      return
    }
    const clip=videoClips(latest.current.spec).find(c=>c.id===s.clipId);if(!clip)return
    const boundary=Math.min(clip.atMs+clip.durationMs,latest.current.spec.durationMs)
    s.ms=Math.max(s.ms,Math.min(boundary,clip.atMs+v.currentTime*1000-clip.inMs));latest.current.onTime?.(s.ms)
    if(v.ended||s.ms>=boundary-10){s.ms=boundary;latest.current.onTime?.(boundary);if(boundary>=latest.current.spec.durationMs)end();else seek(boundary)}
  }
  function stall(){
    const s=state.current,v=element.current
    if(!v||!s.playing||s.waiting||s.holding||!s.clipId)return
    const clipId=s.clipId;tick()
    if(s.waiting||s.clipId!==clipId||!s.playing)return
    // Resume at the buffered source position, never at the old clip in-point.
    s.sourceMs=v.currentTime*1000;s.waiting=true;s.ready=false
    latest.current.onWaiting?.(true)
  }
  control.current={seek,tick,ready,stall}
  useImperativeHandle(ref,()=>({get currentTime(){return state.current.ms/1000},set currentTime(seconds:number){control.current.seek(seconds*1000)},get duration(){return latest.current.spec.durationMs/1000},get readyState(){return state.current.ready?4:0},get paused(){return !state.current.playing},async play(){const s=state.current;if(s.ms>=latest.current.spec.durationMs)control.current.seek(0);s.playing=true;s.gapAt=performance.now();s.gapMs=s.ms;latest.current.onPlay?.();resume()},pause(){state.current.playing=false;element.current?.pause();latest.current.onPause?.()}}),[])
  const signature=JSON.stringify([videoClips(props.spec),props.spec.durationMs,props.spec.videoEditing?.gapFill,props.assets.map(a=>[a.id,a.url])])
  useEffect(()=>{state.current.disposed=false;control.current.seek(state.current.ms)},[signature])
  useEffect(()=>{const timer=setInterval(()=>control.current.tick(),16);return()=>{state.current.disposed=true;state.current.playing=false;clearInterval(timer);element.current?.pause()}},[])
  return <video ref={element} data-sequence-video className={props.className} style={props.style} playsInline crossOrigin="anonymous" preload="auto" muted={props.spec.muted} onWaiting={()=>control.current.stall()} onLoadedMetadata={()=>control.current.ready()} onLoadedData={()=>control.current.ready()} onCanPlay={()=>control.current.ready()} onSeeked={()=>control.current.ready()} onEnded={()=>control.current.tick()} onError={()=>fail(`视频无法解码（${element.current?.error?.code||'unknown'}）`)}/>
})
