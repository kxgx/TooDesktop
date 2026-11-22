import {useEffect,useRef,useState} from 'react'
import {RotateCcw,X} from 'lucide-react'
import rockArt from './assets/rps/rock-v1.png'
import scissorsArt from './assets/rps/scissors-v1.png'
import paperArt from './assets/rps/paper-v1.png'
import type {Command,RpsMove,RpsPresentation,RpsState} from '../../../../packages/contracts/index.ts'
import {useAppearance} from './appearance.ts'
import {rpsJoin,rpsSubtitleAt} from '../../../../packages/core/rps-playback.ts'
import {RpsVideoPlayer} from './rps-video-player.ts'
const names:Record<RpsMove,string>={rock:'石头',scissors:'剪刀',paper:'布'}
const art={rock:rockArt,scissors:scissorsArt,paper:paperArt}
const moves:RpsMove[]=['rock','scissors','paper']

export function RpsControls({initial}:{initial:RpsState}){
 useAppearance()
 const [state,setState]=useState(initial),[pending,setPending]=useState(false),[error,setError]=useState('')
 const current=useRef(state),inFlight=useRef(false);current.current=state
 async function request(command:Command){if(inFlight.current)return;inFlight.current=true;setPending(true);setError('');try{const reply=await window.too.request(command);if(!reply.ok)throw Error(reply.error);if(command.type.startsWith('rps.')&&reply.data)setState(reply.data as RpsState)}catch(e){setError(e instanceof Error?e.message:String(e))}finally{inFlight.current=false;setPending(false)}}
 function choose(move:RpsMove){const s=current.current;if(s.phase==='choosing'&&s.sessionId&&s.roundId)void request({type:'rps.choose',sessionId:s.sessionId,roundId:s.roundId,move})}
 function close(){const s=current.current;if(s.sessionId)void request({type:'rps.stop',sessionId:s.sessionId})}
 useEffect(()=>{
  document.body.classList.add('rps-controls-surface');document.documentElement.classList.add('rps-controls-surface')
  const remove=window.too.subscribe(event=>{if(event.type==='rps-state')setState(event.state)})
  void window.too.request({type:'rps.status'}).then(r=>{if(r.ok)setState(r.data as RpsState)})
  const key=(e:KeyboardEvent)=>{if(e.key==='Escape'){e.preventDefault();close()}else if(['1','2','3'].includes(e.key)){e.preventDefault();choose(moves[Number(e.key)-1])}}
  window.addEventListener('keydown',key);window.too.media({type:'ready'})
  return()=>{remove();window.removeEventListener('keydown',key)}
 },[])
 const result=state.phase==='result',disabled=pending||state.phase!=='choosing'
 return <section className="rps-controls" aria-label="桌面石头剪刀布">
  <header><strong>猜拳</strong><span className="rps-round-number">第 {Math.max(1,state.round)} 局</span><button className="icon-button" aria-label="退出猜拳" title="退出 · Esc" disabled={pending} onClick={close}><X size={15}/></button></header>
  <div className="rps-score" aria-label={`你${state.score.player}比图零零${state.score.tuling}，平局${state.score.ties}次`}><span>你</span><b>{state.score.player}</b><i>:</i><b>{state.score.tuling}</b><span>图零零</span></div>
  <div className="rps-round" aria-live="polite"><strong data-outcome={state.outcome}>{result?(state.outcome==='win'?'你赢啦':state.outcome==='lose'?'图零零赢啦':'平局'):state.phase==='choosing'?'选一个手势':state.phase==='playing'?'图零零出拳中…':state.phase==='stopping'?'正在退出…':'准备中…'}</strong><span>{result&&state.player&&state.opponent?`${names[state.player]} / ${names[state.opponent]}`:''}</span></div>
  <div className="rps-actions">{moves.map((move,i)=><button key={move} className={state.player===move?'rps-choice selected':'rps-choice'} data-move={move} disabled={disabled} onClick={()=>choose(move)} aria-label={`出${names[move]}`}><img src={art[move]} alt="" draggable={false}/><strong>{names[move]}</strong><kbd>{i+1}</kbd></button>)}</div>
  {error?<div className="rps-error" role="alert"><span>{error}</span><button onClick={()=>void window.too.request({type:'app.copy-diagnostics'})}>复制诊断</button><button onClick={()=>setError('')}>关闭</button></div>:<footer><span>Esc 退出</span>{result?<button className="rps-again" disabled={pending} onClick={()=>void request({type:'rps.again',sessionId:state.sessionId!,roundId:state.roundId!})}><RotateCcw size={12}/>再来一局</button>:<span>1 / 2 / 3 出拳</span>}</footer>}
 </section>
}

export function RpsSurface({game}:{game:RpsPresentation}){
 const [state,setState]=useState(game.state),[started,setStarted]=useState(false),videos=useRef<HTMLVideoElement[]>([]),cover=useRef<HTMLCanvasElement>(null),subtitle=useRef<HTMLDivElement>(null),player=useRef<RpsVideoPlayer>(null),current=useRef(state),completed=useRef(''),finishing=useRef(''),startedAt=useRef(0)
 current.current=state
 const fail=(e:unknown)=>window.too.media({type:'error',error:e instanceof Error?e.message:String(e)})
 async function complete(roundId:string){const s=current.current;if(s.phase!=='playing'||!s.sessionId||s.roundId!==roundId||completed.current===s.roundId)return;completed.current=roundId;try{const r=await window.too.request({type:'rps.complete',sessionId:s.sessionId,roundId});if(!r.ok)fail(r.error)}catch(e){fail(e)}}
 async function ended(clip:string){
  const s=current.current;if(s.phase!=='playing'||s.clip!==clip||!s.roundId||finishing.current===s.roundId)return
  finishing.current=s.roundId
  try{if(await player.current?.show('idle',rpsJoin(s.clip,game.media).idleMs/1000,220))await complete(s.roundId)}catch(e){fail(e)}
 }
 useEffect(()=>{
  document.body.classList.add('rps-video-surface');document.documentElement.classList.add('rps-video-surface')
  let disposed=false
  const removeState=window.too.subscribe(event=>{if(event.type==='rps-state')setState(event.state)})
  const removePlay=window.too.onPlay(()=>{startedAt.current=performance.now();setStarted(true)})
  const progress=setInterval(()=>{if(startedAt.current)window.too.media({type:'progress',currentMs:Math.round(performance.now()-startedAt.current)})},200)
  const abort=new AbortController()
  const playback=new RpsVideoPlayer(videos.current,cover.current!,game.volume,(key,timeMs)=>{
   const text=rpsSubtitleAt(game.media.find(a=>a.name===key)?.subtitles??[],timeMs),element=subtitle.current
   if(element&&element.textContent!==text){element.textContent=text;element.dataset.visible=String(!!text)}
  });player.current=playback
  async function ready(){try{await Promise.all(videos.current.map(v=>v.readyState>=2?Promise.resolve():new Promise<void>((yes,no)=>{v.addEventListener('loadeddata',()=>yes(),{once:true,signal:abort.signal});v.addEventListener('error',()=>no(Error('猜拳视频无法解码')),{once:true,signal:abort.signal})})));if(!disposed){playback.prime();window.too.media({type:'ready'})}}catch(e){if(!disposed)fail(e)}}
  void ready();return()=>{disposed=true;abort.abort();removeState();removePlay();clearInterval(progress);playback.dispose();player.current=null}
 },[])
 useEffect(()=>{
  if(!started||!player.current)return
  const clip=state.clip
  void player.current.show(clip,clip==='idle'?undefined:rpsJoin(clip,game.media).entryMs/1000).catch(fail)
 },[started,state.clip,state.roundId])
 return <div className="rps-desktop-video">{game.media.map((asset,i)=><video key={asset.id} ref={v=>{if(v)videos.current[i]=v}} data-rps-clip={asset.name} src={asset.url} preload="auto" muted playsInline onEnded={()=>void ended(asset.name)} onError={()=>fail('猜拳视频读取失败')}/>)}<canvas className="rps-frame-cover" ref={cover} aria-hidden="true"/><div className="rps-subtitle" ref={subtitle} data-visible="false" role="status" aria-live="polite" aria-atomic="true"/></div>
}
