// Retained local players: a decoded incoming frame replaces the previous shot,
// never an empty video surface or a stale seek frame. Only the active clip speaks.
export class RpsVideoPlayer{
 private active?:HTMLVideoElement
 private pending?:AbortController
 private preparing?:HTMLVideoElement
 private disposed=false
 private captionFrame?:{video:HTMLVideoElement;id:number}
 constructor(private videos:HTMLVideoElement[],private cover:HTMLCanvasElement,private volume:number,private onFrame?:(key:string,timeMs:number)=>void){}
 private captions(video:HTMLVideoElement){
  if(!this.onFrame||this.captionFrame?.video===video)return
  if(this.captionFrame)this.captionFrame.video.cancelVideoFrameCallback(this.captionFrame.id)
  const update=()=>{if(this.disposed||this.active!==video)return;this.onFrame?.(video.dataset.rpsClip!,video.currentTime*1000);this.captionFrame={video,id:video.requestVideoFrameCallback(update)}}
  update()
 }
 prime(){this.cover.dataset.visible='false';this.active=this.videos.find(v=>v.dataset.rpsClip==='idle');if(this.active){this.active.loop=true;this.active.dataset.visible='true'}}
 async show(key:string,seekSeconds?:number,blendMs=160):Promise<boolean>{
  if(this.disposed)return false
  const video=this.videos.find(v=>v.dataset.rpsClip===key)
  if(!video)throw Error('猜拳片段不可用')
  // Replay keeps the existing idle clock, including while a return is
  // finishing. Do not seek back to frame zero on every round/state notification.
  if(video===this.active&&!this.pending){video.muted=this.volume===0;video.volume=this.volume/100;await video.play();this.captions(video);return true}
  this.pending?.abort()
  if(this.preparing&&this.preparing!==this.active){this.preparing.pause();this.preparing.muted=true;this.preparing.dataset.warming='false'}
  const operation=new AbortController(),{signal}=operation;this.pending=operation;this.preparing=video
  try{
   video.pause();video.muted=true;video.loop=key==='idle';video.dataset.warming='true'
   const time=seekSeconds??(video===this.active?video.currentTime:0)
   if(Math.abs(video.currentTime-time)>.015||video.seeking){
    const sought=this.waitMedia(video,'seeked',signal);video.currentTime=time;await sought
   }
   await video.play();signal.throwIfAborted()
   await this.frame(video,signal);signal.throwIfAborted()
   const previous=this.active,context=this.cover.getContext('2d')
   if(previous&&previous!==video&&context){
    this.cover.width=previous.videoWidth;this.cover.height=previous.videoHeight
    context.drawImage(previous,0,0);this.cover.dataset.visible='true'
   }
   this.active=video
   this.captions(video)
   for(const v of this.videos){v.dataset.visible=String(v===video);v.dataset.warming='false';if(v!==video){v.pause();v.muted=true}}
   video.volume=this.volume/100;video.muted=this.volume===0
   this.cover.parentElement!.dataset.activeClip=key
   if(previous&&previous!==video&&context&&blendMs&&!matchMedia('(prefers-reduced-motion: reduce)').matches){
    const fade=this.cover.animate([{opacity:1},{opacity:0}],{duration:blendMs,easing:'linear',fill:'forwards'})
    const cancel=()=>fade.cancel();signal.addEventListener('abort',cancel,{once:true})
    try{await fade.finished}finally{signal.removeEventListener('abort',cancel);fade.cancel()}
   }
   signal.throwIfAborted();return true
  }catch(error){if(signal.aborted||this.disposed)return false;throw error}
  finally{
   if(this.pending===operation){
    this.pending=undefined;this.preparing=undefined;this.cover.dataset.visible='false'
    if(this.active!==video){video.pause();video.muted=true;video.dataset.warming='false';video.dataset.visible='false'}
   }
  }
 }
 private waitMedia(video:HTMLVideoElement,event:string,signal:AbortSignal):Promise<void>{
  return new Promise((resolve,reject)=>{
   const done=(error?:unknown)=>{clearTimeout(timer);video.removeEventListener(event,ready);video.removeEventListener('error',failed);signal.removeEventListener('abort',aborted);error?reject(error):resolve()}
   const ready=()=>done(),failed=()=>done(Error('猜拳片段无法解码')),aborted=()=>done(new DOMException('Cancelled','AbortError'))
   const timer=setTimeout(()=>done(Error('猜拳片段准备超时')),8000)
   video.addEventListener(event,ready,{once:true});video.addEventListener('error',failed,{once:true});signal.addEventListener('abort',aborted,{once:true})
  })
 }
 private frame(video:HTMLVideoElement,signal:AbortSignal):Promise<void>{
  return new Promise((resolve,reject)=>{
   const done=(error?:unknown)=>{clearTimeout(timer);video.cancelVideoFrameCallback(frame);signal.removeEventListener('abort',aborted);error?reject(error):resolve()}
   const aborted=()=>done(new DOMException('Cancelled','AbortError'))
   const timer=setTimeout(()=>done(Error('猜拳画面准备超时')),8000)
   const frame=video.requestVideoFrameCallback(()=>done())
   signal.addEventListener('abort',aborted,{once:true})
  })
 }
 dispose(){this.disposed=true;this.pending?.abort();if(this.captionFrame)this.captionFrame.video.cancelVideoFrameCallback(this.captionFrame.id);this.onFrame?.('',0);for(const v of this.videos){v.pause();v.muted=true}}
}
