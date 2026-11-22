import {useEffect,useRef,useState} from 'react'
import type {CompanionState} from '../../../../packages/contracts/companion.ts'
import recorderWorklet from './audio-recorder.worklet.js?url'
import { audioDeviceId, useSpeaker } from './audio-devices.ts'

export function voiceWav(chunks:Float32Array[],sampleRate:number){
 const length=chunks.reduce((n,c)=>n+c.length,0),input=new Float32Array(length);let offset=0;for(const c of chunks){input.set(c,offset);offset+=c.length}
 const samples=Math.floor(length*16000/sampleRate),buffer=new ArrayBuffer(44+samples*2),view=new DataView(buffer)
 const word=(at:number,value:string)=>[...value].forEach((c,i)=>view.setUint8(at+i,c.charCodeAt(0)))
 word(0,'RIFF');view.setUint32(4,buffer.byteLength-8,true);word(8,'WAVE');word(12,'fmt ');view.setUint32(16,16,true);view.setUint16(20,1,true);view.setUint16(22,1,true);view.setUint32(24,16000,true);view.setUint32(28,32000,true);view.setUint16(32,2,true);view.setUint16(34,16,true);word(36,'data');view.setUint32(40,samples*2,true)
 for(let i=0;i<samples;i++){const start=i*sampleRate/16000,end=(i+1)*sampleRate/16000;let sum=0;for(let j=Math.floor(start);j<Math.ceil(end);j++)sum+=(input[j]||0)*Math.max(0,Math.min(end,j+1)-Math.max(start,j));view.setInt16(44+i*2,Math.round(Math.max(-1,Math.min(1,sum/(end-start)))*32767),true)}
 let binary='';for(const chunk of new Uint8Array(buffer))binary+=String.fromCharCode(chunk);return btoa(binary)
}
export function useCompanion(target:'orb'|'main',playback=true){
 const [state,setState]=useState<CompanionState>(),[error,setError]=useState(''),level=useRef<HTMLElement|null>(null),audio=useRef<HTMLAudioElement|null>(null),context=useRef<AudioContext|null>(null),gain=useRef<GainNode|null>(null),last=useRef<string|undefined>(undefined),frame=useRef(0)
 const unlock=()=>{context.current??=new AudioContext();void context.current.resume()}
 useEffect(()=>{
  const unsubscribe=window.too.subscribe(event=>{if(event.type==='companion')setState(event.state)})
  void window.too.companion({type:'status'}).then(r=>{if(r.ok)setState(r.state);else setError(r.error)}).catch(()=>setError('图零零暂时未连接'))
  return()=>{unsubscribe();if(last.current)void window.too.companion({type:'playback',id:last.current,state:'cancelled'}).catch(()=>{});audio.current?.pause();cancelAnimationFrame(frame.current);void context.current?.close()}
 },[])
 useEffect(()=>{
  if(!playback||!state?.speech||state.speech.target!==target){audio.current?.pause();cancelAnimationFrame(frame.current);level.current?.style.setProperty('--voice-level','0');return}
  const speech=state.speech;if(last.current===speech.id)return;last.current=speech.id
  const player=audio.current=new Audio(speech.url);player.crossOrigin='anonymous';context.current??=new AudioContext();const ctx=context.current,source=ctx.createMediaElementSource(player),volume=gain.current=ctx.createGain(),analyser=ctx.createAnalyser();analyser.fftSize=256;volume.gain.value=(state.volume??80)/100;source.connect(volume);volume.connect(analyser);analyser.connect(ctx.destination);const values=new Uint8Array(analyser.fftSize)
  let disposed=false,previous=0
  const tick=(now:number)=>{if(disposed)return;if(now-previous>=32){previous=now;analyser.getByteTimeDomainData(values);let sum=0;for(const v of values)sum+=((v-128)/128)**2;level.current?.style.setProperty('--voice-level',String(Math.min(1,Math.sqrt(sum/values.length)*7)))}frame.current=requestAnimationFrame(tick)}
  const acknowledge=(value:'started'|'ended'|'failed')=>void window.too.companion({type:'playback',id:speech.id,state:value}).then(r=>{if(r.ok)setState(r.state)})
  player.onended=()=>acknowledge('ended');player.onerror=()=>{setError('声音播放失败，请重试或复制诊断');acknowledge('failed')}
  void useSpeaker(ctx,state.devices?.speaker||'').then(()=>ctx.resume()).then(()=>player.play()).then(()=>{acknowledge('started');frame.current=requestAnimationFrame(tick)}).catch(()=>{setError('声音暂时无法播放，请重新点击语音按钮');acknowledge('failed')})
  return()=>{disposed=true;cancelAnimationFrame(frame.current);player.pause();source.disconnect();volume.disconnect();if(gain.current===volume)gain.current=null;analyser.disconnect();level.current?.style.setProperty('--voice-level','0')}
 },[state?.speech?.id,target,playback])
 useEffect(()=>{if(gain.current)gain.current.gain.value=(state?.volume??80)/100},[state?.volume])
 return{state,setState,error,setError,level,unlock}
}
/** microphone: the name chosen in 设置 → 对话与语音 (empty = the system default). */
export async function recordCompanion(onDone:(audio:string,heard:boolean)=>void,onError:(message:string)=>void,microphone=''){
 const device=await audioDeviceId('audioinput',microphone)
 const stream=await navigator.mediaDevices.getUserMedia({audio:{echoCancellation:true,noiseSuppression:true,autoGainControl:true,...(device?{deviceId:{exact:device}}:{})},video:false}),context=new AudioContext(),chunks:Float32Array[]=[]
 let source:MediaStreamAudioSourceNode|undefined,node:AudioWorkletNode|undefined,gain:GainNode|undefined,stopped=false
 const stop=(submit:boolean,heard=true)=>{if(stopped)return;stopped=true;node?.disconnect();source?.disconnect();gain?.disconnect();stream.getTracks().forEach(t=>t.stop());void context.close();if(submit)onDone(voiceWav(chunks,context.sampleRate),heard)}
 try{await context.audioWorklet.addModule(recorderWorklet);source=context.createMediaStreamSource(stream);node=new AudioWorkletNode(context,'companion-recorder');gain=context.createGain();gain.gain.value=0;source.connect(node);node.connect(gain);gain.connect(context.destination);node.port.onmessage=e=>{if(stopped)return;if(e.data.audio)chunks.push(new Float32Array(e.data.audio));if(e.data.done)stop(true,e.data.heard)};node.onprocessorerror=()=>{stop(false);onError('录音中断，请重新开始')};await context.resume();return stop}catch(error){stop(false);throw error}
}
