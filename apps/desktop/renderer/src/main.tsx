import React, { useEffect, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import type { DesktopApi, SurfacePayload } from '../../../../packages/contracts/index.ts'
import '@xyflow/react/dist/base.css'
import './themes.css'
import './style.css'
import './editor.css'
import './generation-runtime.css'
import './generation.css'
import './studio.css'
import './experience.css'
import './desktop.css'
import './desktop-interaction.css'
import './media.css'
import './music-mode.css'
import { MusicSurface } from './music-surface.tsx'
import {RpsSurface,RpsControls} from './rps-game.tsx'
import './rps-game.css'
import './redesign.css'
import { App } from './app.tsx'
import { InteractionSurface } from './interaction-surface.tsx'
import { MediaEditSurface } from './media-edit-surface.tsx'
import { IconLayer, type IconLayerHandle } from './icon-layer.tsx'
import { SequenceVideo, type SequenceVideoHandle } from './sequence-video.tsx'
import { DesktopLoading, DesktopLoadingSurface } from './desktop-loading.tsx'
function OverlaySurface({payload}:{payload:Extract<SurfacePayload,{kind:'overlay'}>}) {
  const [waiting,setWaiting]=useState(true)
  const video=useRef<SequenceVideoHandle>(null),icons=useRef<IconLayerHandle>(null),mediaReady=useRef(false),iconsReady=useRef(!payload.desktop),sent=useRef(false),last=useRef(-100)
  function ready(){if(mediaReady.current&&iconsReady.current&&!sent.current){sent.current=true;window.too.media({type:'ready'})}}
  useEffect(()=>{document.body.classList.add('media-surface');document.documentElement.classList.add('media-surface');return window.too.onPlay(()=>{void video.current?.play().catch(error=>window.too.media({type:'error',error:String(error)}))})},[])
  const d=payload.desktop,placement=d?{position:'absolute' as const,left:`${(d.primary.x-d.bounds.x)/d.bounds.width*100}%`,top:`${(d.primary.y-d.bounds.y)/d.bounds.height*100}%`,width:`${d.primary.width/d.bounds.width*100}%`,height:`${d.primary.height/d.bounds.height*100}%`}:{}
  return <><div className="sequence-video-backdrop" style={placement}/><SequenceVideo ref={video} spec={payload.spec} volume={payload.volume} assets={payload.assets||[payload.asset]} className="surface-video" style={{...placement,objectFit:payload.spec.fit}} onWaiting={waiting=>{setWaiting(waiting);window.too.media({type:'waiting',waiting})}} onReady={()=>{mediaReady.current=true;ready()}} onTime={ms=>{icons.current?.update(ms);if(ms-last.current>=40){last.current=ms;window.too.media({type:'progress',currentMs:Math.round(ms)})}}} onEnded={()=>window.too.media({type:'ended'})} onError={error=>window.too.media({type:'error',error})}/>{waiting&&<DesktopLoading style={placement}/>} {d&&<IconLayer ref={icons} desktop={d} actions={payload.spec.actions} onReady={()=>{iconsReady.current=true;ready()}} onError={error=>window.too.media({type:'error',error})}/>}<div className="emergency">Ctrl + Alt + Esc</div></>
}
declare global { interface Window { too: DesktopApi } }
const time = (ms: number) => (ms / 1000).toFixed(1)
function ProbeSurface({payload}:{payload:Extract<SurfacePayload,{kind:'probe'}>}) {
  const video=useRef<HTMLVideoElement>(null),sent=useRef(false)
  useEffect(()=>{document.body.classList.add('media-surface');document.documentElement.classList.add('media-surface')},[])
  function ready(){
    if(sent.current||!video.current)return
    const element=video.current
    if(!Number.isFinite(element.duration)){element.currentTime=1e9;return}
    sent.current=true
    const canvas=document.createElement('canvas'),audio=payload.mediaKind==='audio',scale=audio?1:Math.min(640/element.videoWidth,640/element.videoHeight)
    canvas.width=audio?640:Math.max(1,Math.round(element.videoWidth*scale));canvas.height=audio?360:Math.max(1,Math.round(element.videoHeight*scale))
    const context=canvas.getContext('2d')!
    if(audio){const styles=getComputedStyle(document.documentElement);context.fillStyle=styles.getPropertyValue('--panel');context.fillRect(0,0,canvas.width,canvas.height);context.strokeStyle=styles.getPropertyValue('--pink');context.lineWidth=8;context.beginPath();for(let x=0;x<=canvas.width;x+=12){const y=canvas.height/2+Math.sin(x/28)*(35+(x%60));x?context.lineTo(x,y):context.moveTo(x,y)}context.stroke()}
    else context.drawImage(element,0,0,canvas.width,canvas.height)
    window.too.media({type:'probe',width:audio?0:element.videoWidth,height:audio?0:element.videoHeight,durationMs:Math.round(element.duration*1000),thumbnail:canvas.toDataURL('image/png')})
  }
  return <video ref={video} crossOrigin="anonymous" className="surface-video" src={payload.url} preload="auto" muted onLoadedData={ready} onSeeked={ready} onCanPlay={ready} onError={()=>window.too.media({type:'error',error:'视频或音频无法解码'})}/>
}
// Entry-module hot updates must reuse the root, otherwise old sidebar/header portals survive.
const root:Root=import.meta.hot?.data.root||createRoot(document.getElementById('root')!)
let disposed=false
if(import.meta.hot){import.meta.hot.data.root=root;import.meta.hot.dispose(()=>{disposed=true})}
async function boot() { const payload = await window.too.surface(); if(disposed)return; root.render(payload.kind === 'main' ? <App/> : payload.kind==='rps-game'?<RpsSurface game={payload.game}/>:payload.kind==='rps-controls'?<RpsControls initial={payload.state}/>:payload.kind==='desktop-loading'?<DesktopLoadingSurface/>: payload.kind==='interaction-launcher'?<InteractionSurface initial={payload.state} panelOnly={payload.panelOnly}/>: payload.kind === 'media-edit' ? <MediaEditSurface payload={payload}/> : payload.kind==='overlay' ? payload.music?<MusicSurface payload={payload}/>:<OverlaySurface payload={payload}/> : <ProbeSurface payload={payload}/> ) }
void boot()
