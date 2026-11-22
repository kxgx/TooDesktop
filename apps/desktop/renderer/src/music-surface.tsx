import {useEffect,useRef} from 'react'
import type {MusicPulse,SurfacePayload} from '../../../../packages/contracts/index.ts'
import {MusicDance,musicAnchors,musicPose} from '../../../../packages/core/music-motion.ts'
import {MusicWaveform,musicWaveformBars,musicWaveformRect} from '../../../../packages/core/music-waveform.ts'
type Payload=Extract<SurfacePayload,{kind:'overlay'}>
// One compositor clock, persistent sprites, transform-only writes. No React frame state.
export function MusicSurface({payload}:{payload:Payload}){
 const videos=useRef<HTMLVideoElement[]>([]),nodes=useRef<(HTMLDivElement|null)[]>([]),images=useRef<(HTMLImageElement|null)[]>([]),root=useRef<HTMLDivElement>(null)
 const d=payload.desktop!,music=payload.music!,ready=useRef(false),started=useRef(false),pulse=useRef<MusicPulse>({sequence:0,level:0,strength:0,playing:false}),pulseAt=useRef(0),modePlaying=useRef(false)
 const dance=useRef(new MusicDance()),styles=useRef<string[]>([]),imageStyles=useRef<string[]>([])
 const safeTargets=useRef(music.targets.map(t=>{const area=d.displays.find(display=>t.x+t.width/2>=display.bounds.x&&t.x+t.width/2<display.bounds.x+display.bounds.width&&t.y+t.height/2>=display.bounds.y&&t.y+t.height/2<display.bounds.y+display.bounds.height)?.workArea||t;const x=Math.max(t.x,area.x),y=Math.max(t.y,area.y);return{x,y,width:Math.max(1,Math.min(t.x+t.width,area.x+area.width)-x),height:Math.max(1,Math.min(t.y+t.height,area.y+area.height)-y)}}))
 const anchors=useRef(musicAnchors(d.icons,d.bounds,safeTargets.current))
 const waveform=useRef(new MusicWaveform()),waveNodes=useRef<(HTMLElement|null)[][]>([]),waveStyles=useRef<string[]>([])
 useEffect(()=>{
  document.body.classList.add('media-surface');document.documentElement.classList.add('media-surface')
  const layer=root.current!;const resize=new ResizeObserver(()=>{layer.style.transform=`scale(${window.innerWidth/d.bounds.width})`});resize.observe(document.body);layer.style.transform=`scale(${window.innerWidth/d.bounds.width})`
  let cancelled=false,frame=0,previous=performance.now(),begin=0,lastReport=0,lastMediaMs=0,mediaStarted=false
  const removePlay=window.too.onPlay(()=>{if(started.current)return;started.current=true;begin=performance.now();previous=begin})
  const removePulse=window.too.subscribe(event=>{if(event.type==='music-pulse'){pulse.current=event.pulse;pulseAt.current=performance.now()}})
  const motion=matchMedia('(prefers-reduced-motion: reduce)')
  async function prepare(){try{await Promise.all([...images.current.map(image=>image!.decode()),...videos.current.map(v=>v.readyState>=2?Promise.resolve():new Promise<void>((yes,no)=>{v.addEventListener('loadeddata',()=>yes(),{once:true});v.addEventListener('error',()=>no(Error('音乐视频无法解码')),{once:true})}))]);await document.fonts.ready;if(!cancelled){
    // Measure painted content once, not Shell's padded item cells or frame-time layout.
    anchors.current=musicAnchors(d.icons.map((icon,i)=>{const label=nodes.current[i]?.querySelector('span');return{...icon,height:label?Math.min(icon.height,Math.max(icon.imageSize,Math.ceil(label.offsetTop+label.offsetHeight))):icon.height}}),d.bounds,safeTargets.current)
    ready.current=true;window.too.media({type:'ready'})}}catch(error){if(!cancelled)window.too.media({type:'error',error:String(error)})}}
  function tick(now:number){if(cancelled)return;frame=requestAnimationFrame(tick);if(!started.current||!ready.current){previous=now;return}const delta=(now-previous)/1000;previous=now;const p=pulse.current,playing=p.playing&&now-pulseAt.current<1600
   if(playing!==modePlaying.current||!mediaStarted){mediaStarted=true;modePlaying.current=playing;for(const v of videos.current){if(playing)void v.play().catch(error=>window.too.media({type:'error',error:String(error)}));else v.pause()}}
   const field=dance.current.step({...p,playing},delta),reduced=motion.matches||music.reduceMotion
   for(let i=0;i<d.icons.length;i++){const node=nodes.current[i],image=images.current[i];if(!node||!image)continue;const pose=reduced?{x:0,y:0,rotation:0,scaleX:1,scaleY:1}:musicPose(anchors.current[i],field);const value=`translate3d(0,${pose.y.toFixed(2)}px,0)`;if(styles.current[i]!==value){styles.current[i]=value;node.style.transform=value}const shape=`scale(${pose.scaleX.toFixed(4)},${pose.scaleY.toFixed(4)})`;if(imageStyles.current[i]!==shape){imageStyles.current[i]=shape;image.style.transform=shape}}
   const levels=waveform.current.step({...p,playing},delta)
   for(let i=0;i<musicWaveformBars;i++){const value=`scaleY(${(reduced?0:levels[i]).toFixed(4)})`;if(waveStyles.current[i]!==value){waveStyles.current[i]=value;for(const row of waveNodes.current){const bar=row[i];if(bar)bar.style.transform=value}}}
   // The first RAF timestamp can precede the IPC play callback within the same frame.
   // Native media progress is unsigned and monotonic; never send that negative first sample.
   if(now-lastReport>100){lastReport=now;lastMediaMs=Math.max(lastMediaMs,0,Math.round(now-begin));window.too.media({type:'progress',currentMs:lastMediaMs})}
  }
  frame=requestAnimationFrame(tick);void prepare()
  return()=>{cancelled=true;cancelAnimationFrame(frame);resize.disconnect();removePlay();removePulse();for(const v of videos.current)v.pause()}
 },[payload])
 return <div className="music-scene" ref={root} style={{width:d.bounds.width,height:d.bounds.height}}>
  {music.targets.map((t,i)=><video key={i} ref={node=>{if(node)videos.current[i]=node}} className="music-scene-video" style={{left:t.x-d.bounds.x,top:t.y-d.bounds.y,width:t.width,height:t.height,objectFit:payload.spec.fit}} src={payload.asset.url} muted loop playsInline preload="auto" onError={()=>window.too.media({type:'error',error:'打碟视频播放失败'})}/>)}
  {d.icons.map((icon,i)=>anchors.current[i].target?<div key={icon.id} ref={node=>{nodes.current[i]=node}} className="desktop-icon-sprite music-icon-sprite" style={{left:icon.x,top:icon.y,width:icon.width,height:icon.height,opacity:d.iconsVisible?1:0}}><img ref={node=>{images.current[i]=node}} src={icon.image} alt="" draggable={false} style={{width:icon.imageSize,height:icon.imageSize}}/><span style={{fontSize:Math.max(11,Math.round(icon.imageSize/4))}}>{icon.name}</span></div>:null)}
  {music.targets.map((target,t)=>{const r=musicWaveformRect(target,d.bounds,d.displays);return <div key={t} className="music-waveform" aria-hidden="true" style={{left:r.x,top:r.y,width:r.width,height:r.height}}>{Array.from({length:musicWaveformBars},(_,i)=><i key={i} ref={node=>{(waveNodes.current[t]??=[])[i]=node}} style={{opacity:.5+.5*(1-Math.abs(i-(musicWaveformBars-1)/2)/((musicWaveformBars-1)/2))}}/>)}</div>})}
 </div>
}
