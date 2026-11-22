import { useRef,useState,type PointerEvent } from 'react'
import { Film } from 'lucide-react'
import type { Asset,EventDraft,VideoClip } from '../../../../packages/contracts/index.ts'
import { videoEditing,videoEnd } from '../../../../packages/events/video-editing.ts'
import { videoClips } from '../../../../packages/events/video.ts'
import { snapTime } from '../../../../packages/events/timeline.ts'
import { friendlyAssetName } from './asset-name.ts'
type Props={viewDuration:number;spec:EventDraft;assets:Asset[];selectedId?:string;cursor:number;snapping:boolean;onSelect(id?:string):void;onChange(id:string,patch:Partial<VideoClip>):void;onAdd(id:string,at?:number):void;onSeek(ms:number):void;onPause():void}
export function VideoTrack({viewDuration,spec,assets,selectedId,cursor,snapping,onSelect,onChange,onAdd,onSeek,onPause}:Props){
 const track=useRef<HTMLDivElement>(null),gesture=useRef<{clip:VideoClip;x:number;edge:string;patch?:Partial<VideoClip>}|undefined>(undefined),[ghost,setGhost]=useState<VideoClip>(),[drop,setDrop]=useState<number>()
 const clips=videoClips(spec),duration=viewDuration
 function time(x:number){const r=track.current!.getBoundingClientRect();return Math.max(0,Math.min(duration,(x-r.left)/r.width*duration))}
 function dropTime(x:number){const at=time(x);if(!videoEditing(spec).autoJoin)return at;return clips.find(c=>at<c.atMs+c.durationMs/2)?.atMs??videoEnd(spec)}
 function cancel(){gesture.current=undefined;setGhost(undefined);setDrop(undefined)}
 function move(e:PointerEvent<HTMLButtonElement>){const g=gesture.current;if(!g||Math.abs(e.clientX-g.x)<3)return;onPause();const c=g.clip,dt=(e.clientX-g.x)/track.current!.clientWidth*duration,asset=assets.find(a=>a.id===c.assetId)
  let target=(g.edge==='end'?c.atMs+c.durationMs:c.atMs)+dt
  if(snapping&&!e.altKey)target=snapTime(target,[0,duration,cursor,...clips.filter(o=>o.id!==c.id).flatMap(o=>[o.atMs,o.atMs+o.durationMs])],8/track.current!.clientWidth*duration).value
  if(g.edge==='start'){const at=Math.round(Math.max(0,c.atMs-c.inMs,Math.min(c.atMs+c.durationMs-100,target)));g.patch={atMs:at,inMs:c.inMs+at-c.atMs,durationMs:c.durationMs+c.atMs-at}}
  else if(g.edge==='end')g.patch={durationMs:Math.round(Math.max(100,Math.min((asset?.durationMs||c.inMs+c.durationMs)-c.inMs,target-c.atMs)))}
  else g.patch={atMs:Math.round(Math.max(0,target))}
  if(g.edge==='move'&&videoEditing(spec).autoJoin){const others=clips.filter(o=>o.id!==c.id);setDrop(others.find(o=>(g.patch?.atMs||0)<o.atMs+o.durationMs/2)?.atMs??videoEnd(spec))}
  setGhost({...c,...g.patch})
 }
 return <div ref={track} className="sequence-video-track" onClick={()=>onSelect()} onKeyDown={e=>{if(e.key==='Escape'){e.preventDefault();e.stopPropagation();cancel()}}} onDragOver={e=>{if(e.dataTransfer.types.includes('application/x-too-video')){e.preventDefault();e.stopPropagation();e.dataTransfer.dropEffect='copy';setDrop(dropTime(e.clientX))}}} onDragLeave={()=>setDrop(undefined)} onDrop={e=>{const id=e.dataTransfer.getData('application/x-too-video');if(!id)return;e.preventDefault();e.stopPropagation();let at=dropTime(e.clientX);if(snapping)at=snapTime(at,[0,duration,...clips.flatMap(c=>[c.atMs,c.atMs+c.durationMs])],10/track.current!.clientWidth*duration).value;setDrop(undefined);onAdd(id,Math.round(at))}}>
  {spec.durationMs>videoEnd(spec)&&clips.length>0&&<span className="video-tail-area" style={{left:`${videoEnd(spec)/duration*100}%`,width:`${(spec.durationMs-videoEnd(spec))/duration*100}%`}}>动作 / 收尾 · {videoEditing(spec).gapFill==='hold'?'保持末帧':'黑场'}</span>}
  {!clips.length&&<span className="empty-track">把视频拖到这里，可添加多个片段</span>}
  {clips.map(original=>{const c=ghost?.id===original.id?ghost:original,asset=assets.find(a=>a.id===c.assetId);return <button key={c.id} data-video-clip={c.id} className={`video-timeline-clip ${selectedId===c.id?'selected':''}`} aria-label={`视频片段 ${asset?friendlyAssetName(asset):'素材缺失'} ${c.atMs/1000}秒`} title={`${asset?.name}\n单击选中 · 双击定位 · 拖动移动 · 两端裁剪`} style={{left:`${c.atMs/duration*100}%`,width:`${c.durationMs/duration*100}%`,backgroundImage:`linear-gradient(90deg,var(--track-video-wash),var(--track-video-wash)),url(${asset?.thumbnail||''})`}} onClick={e=>{e.stopPropagation();onSelect(c.id)}} onDoubleClick={()=>{onPause();onSeek(c.atMs)}} onPointerDown={e=>{if(e.button!==0)return;e.stopPropagation();onSelect(c.id);e.currentTarget.setPointerCapture(e.pointerId);gesture.current={clip:original,x:e.clientX,edge:(e.target as HTMLElement).dataset.edge||'move'}}} onPointerMove={move} onPointerUp={e=>{if(gesture.current?.patch)onChange(original.id,gesture.current.patch);cancel();if(e.currentTarget.hasPointerCapture(e.pointerId))e.currentTarget.releasePointerCapture(e.pointerId)}} onPointerCancel={cancel} onLostPointerCapture={cancel} onKeyDown={e=>{if(['ArrowLeft','ArrowRight'].includes(e.key)){e.preventDefault();e.stopPropagation();onChange(c.id,{atMs:Math.max(0,c.atMs+(e.key==='ArrowRight'?1:-1)*(e.shiftKey?10:100))})}}}><i data-edge="start" className="video-trim start"/><Film size={13}/><span>{asset?friendlyAssetName(asset):'素材缺失'}</span><small>{(c.durationMs/1000).toFixed(2)}s</small><i data-edge="end" className="video-trim end"/></button>})}
  {drop!==undefined&&<i className="video-drop-guide" style={{left:`${drop/duration*100}%`}}/>}
 </div>
}
