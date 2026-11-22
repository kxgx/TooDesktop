import { Check, Clapperboard, Coffee, Gamepad2, Headphones, Play, X } from 'lucide-react'
import {MusicControls,musicActive} from './music-mode.tsx'
import type {Command} from '../../../../packages/contracts/index.ts'
import type { DesktopInteractionState } from '../../../../packages/contracts/index.ts'

export function InteractionMenu({state,pending,onTrigger,onGame,onClose}:{state:DesktopInteractionState;pending:boolean;onTrigger(id:string):void;onGame():void;onClose():void}){
  const musical=musicActive(state.music)
  const request=async(command:Command)=>{const r=await window.too.request(command);if(!r.ok)throw Error(r.error);return r.data}
  const busy=['preparing','running','restoring'].includes(state.phase)
  return <section className="interaction-menu" role="dialog" aria-label="选择桌面互动" onKeyDown={e=>{if(e.key==='Escape'){e.stopPropagation();onClose()}}}>
    <header><div><Clapperboard size={17}/><strong>{musical?'随音乐，动起来':'来点互动'}</strong><span>{state.outfitName||'图零零'}</span></div><button className="icon-button" aria-label="关闭互动菜单" onClick={onClose}><X size={16}/></button></header>
    {musical&&state.music?<MusicControls state={state.music} pending={pending} request={request}/>:<><div className="interaction-mode-entries">{state.music?.available&&<button className="interaction-music-entry" disabled={pending||busy} onClick={()=>void request({type:'music.start',outfitId:state.music!.outfitId!}).catch(()=>{})}><Headphones size={15}/><span>音乐模式<small>图标跟随节奏</small></span></button>}<button className="interaction-music-entry" aria-label="到桌面玩石头剪刀布" disabled={pending||busy||!state.outfitId||!state.rps?.available} onClick={onGame}><Gamepad2 size={17}/><span>石头剪刀布<small>桌面小游戏 · 装扮专属</small></span></button></div>{state.items.length?<div className="interaction-items">{state.items.map(item=><button className="interaction-item" key={item.eventId} disabled={pending||busy||!item.available} onClick={()=>onTrigger(item.eventId)} aria-label={`开始互动 ${item.name}`}>
      <div className="interaction-cover">{item.thumbnail?<img src={item.thumbnail} alt=""/>:<Clapperboard size={24}/>}<span><Play size={12}/>{(item.durationMs/1000).toFixed(1)}秒</span></div><strong>{item.name}</strong><small>{item.available?'点击开始':'素材不可用'}</small>
    </button>)}</div>:<div className="interaction-empty"><Clapperboard size={25}/><strong>{state.outfitId?'这套装扮还没有互动':'先启用一套图零零桌面'}</strong><span>{state.outfitId?'有新的互动后，会出现在这里。':'在衣橱里选择装扮，点击「设为桌面」。'}</span></div>}</>}
    <footer>{musical?'音乐模式不接管鼠标 · 退出后恢复日常':busy?'演出进行中 · Ctrl + Alt + Esc 退出':'小游戏可直接点击 · 桌面演出 Ctrl + Alt + Esc 退出'}</footer>
  </section>
}

/** The orb's 待机 tab: all of the applied outfit's dailies (videos and pictures); pick one to show it on the desktop now. */
export function IdleMenu({state,pending,onPlay,onClose}:{state:DesktopInteractionState;pending:boolean;onPlay(assetId:string):void;onClose():void}){
  const busy=['preparing','running','restoring'].includes(state.phase)
  const short=(name:string)=>{const prefix=(state.outfitName||'')+' · ';return (name.startsWith(prefix)?name.slice(prefix.length):name).replace(/\.(mp4|webm|mov)$/i,'')}
  return <section className="interaction-menu" role="dialog" aria-label="选择待机动画" onKeyDown={e=>{if(e.key==='Escape'){e.stopPropagation();onClose()}}}>
    <header><div><Coffee size={17}/><strong>换个待机动画</strong><span>{state.outfitName||'图零零'}</span></div><button className="icon-button" aria-label="关闭待机菜单" onClick={onClose}><X size={16}/></button></header>
    {state.dailies.length?<div className="interaction-items">{state.dailies.map(item=><button key={item.assetId} className={`interaction-item ${item.current?'current':''}`} disabled={pending||busy} aria-pressed={item.current} onClick={()=>onPlay(item.assetId)}>
      <div className="interaction-cover">{item.thumbnail?<img src={item.thumbnail} alt=""/>:<Coffee size={24}/>}<span>{item.current?<><Check size={12}/>正在播放</>:<><Play size={12}/>{item.durationMs?`${(item.durationMs/1000).toFixed(1)}秒`:'静态'}</>}</span></div><strong>{short(item.name)}</strong><small>{item.current?'正在桌面上播放':'点击在桌面上播放'}</small>
    </button>)}</div>:<div className="interaction-empty"><Coffee size={25}/><strong>{state.outfitId?'这套装扮还没有待机动画':'先启用一套图零零桌面'}</strong><span>{state.outfitId?'在衣橱的「本套内容」里可以添加视频。':'在衣橱里选择装扮，点击「设为桌面」。'}</span></div>}
    <footer>{busy?'演出进行中 · 结束后再切换':'切换后会接着按播放列表轮播'}</footer>
  </section>
}
