import {useState} from 'react'
import {ArrowLeft,ArrowUpRight,Check,Gamepad2,Headphones,Play,Square} from 'lucide-react'
import type {Command,Snapshot} from '../../../../packages/contracts/index.ts'
import {desktopInteraction} from '../../../../packages/core/desktop-interaction.ts'
import {MusicControls,MusicPanel} from './music-mode.tsx'
import musicArt from './assets/wardrobe-hub/music.webp'
import gameArt from './assets/wardrobe-hub/game.webp'

export type WardrobeActivity='music'|'game'
export function WardrobeShortcuts({activity,onOpen}:{activity:WardrobeActivity|null;onOpen(value:WardrobeActivity):void}){
 return <footer className="wardrobe-shortcuts" aria-label="和图零零一起">
  <button className="wardrobe-portal" aria-label="听首歌" aria-pressed={activity==='music'} onClick={()=>onOpen('music')}><img src={musicArt} alt=""/><span><strong>听首歌</strong><small>桌面跟着节奏动</small></span></button>
  <button className="wardrobe-portal" aria-label="玩个小游戏" aria-pressed={activity==='game'} onClick={()=>onOpen('game')}><img src={gameArt} alt=""/><span><strong>玩个小游戏</strong><small>和图零零猜拳</small></span></button>
 </footer>
}

/** Mode entries resolve the applied desktop; wardrobe browsing never supplies an outfit ID. */
export function WardrobeActivityPanel({activity,snapshot,pending,request,onBack}:{activity:WardrobeActivity;snapshot:Snapshot;pending:boolean;request(c:Command):Promise<unknown>;onBack():void}){
 const [manage,setManage]=useState(false),interaction=desktopInteraction(snapshot),music=snapshot.music,rps=snapshot.rps
 const busy=['preparing','running','restoring'].includes(snapshot.event.phase),playing=!!rps&&!['idle','failed'].includes(rps.phase)
 const canPlay=!!interaction.outfitId&&!!rps?.available&&(!busy||snapshot.event.kind==='music'||snapshot.event.kind==='rps')
 return <section className="wardrobe-activity" aria-label={activity==='music'?'衣橱音乐模式':'衣橱小游戏'}>
  <header className="wardrobe-activity-heading"><button autoFocus className="text-button" aria-label="返回衣橱" onClick={onBack}><ArrowLeft size={15}/>衣橱</button><span>{activity==='music'?<Headphones size={15}/>:<Gamepad2 size={16}/>} {activity==='music'?'听首歌':'玩个小游戏'}</span></header>
  <div className="wardrobe-activity-scroll">
   <div className="wardrobe-activity-poster"><img src={activity==='music'?musicArt:gameArt} alt=""/><strong>{activity==='music'?'让日常，有点节奏':'今天，谁会赢呢？'}</strong></div>
   <div className="wardrobe-activity-body">
    <div className="wardrobe-applied-outfit"><span><Check size={12}/>当前桌面</span><strong>{interaction.outfitName||'尚未启用图零零桌面'}</strong></div>
    {activity==='music'?<>
     {music?<MusicControls state={music} pending={pending||(busy&&snapshot.event.kind!=='music')} request={request} onManage={()=>setManage(true)}/>:<p className="wardrobe-activity-note">音乐模式正在准备，请稍后再试。</p>}
     {music&&<label className="wardrobe-music-reminder"><span>播放音乐时提醒我</span><input type="checkbox" aria-label="播放音乐时提醒我" checked={music.enabled} disabled={pending} onChange={e=>void request({type:'music.settings',enabled:e.target.checked}).catch(()=>{})}/></label>}
     <p className="wardrobe-activity-note">播放电脑里的音乐，图零零打碟，桌面图标跟着节奏弹跳。退出后回到原来的日常。</p>
     {music?.monitor==='unavailable'&&<p className="wardrobe-activity-note" role="status">系统声音暂不可用，正在等待音频设备。<button className="text-button" onClick={()=>void request({type:'app.copy-diagnostics'}).catch(()=>{})}>复制诊断</button></p>}
    </>:<>
     <div className="wardrobe-game-title"><strong>石头剪刀布</strong><span>装扮专属</span></div>
     <p className="wardrobe-activity-note">在桌面和图零零玩一局。视频铺满屏幕，点击悬浮选项出拳，也可以按 1 / 2 / 3。</p>
     <div className="wardrobe-game-steps"><span>选择手势</span><ArrowUpRight size={13}/><span>一起出拳</span><ArrowUpRight size={13}/><span>揭晓结果</span></div>
     {!interaction.outfitId&&<p className="wardrobe-activity-note">先选择一套装扮，点击「设为桌面」，就可以开始了。</p>}
     {interaction.outfitId&&!rps?.available&&<p className="wardrobe-activity-note" role="status">正在等待桌面播放器就绪。</p>}
     {busy&&snapshot.event.kind!=='music'&&snapshot.event.kind!=='rps'&&<p className="wardrobe-activity-note" role="status">当前演出结束后就可以开始。</p>}
     {rps?.error&&<p className="wardrobe-activity-error" role="alert">{rps.error}<button className="text-button" onClick={()=>void request({type:'app.copy-diagnostics'}).catch(()=>{})}>复制诊断</button></p>}
     <button className="primary wardrobe-game-start" disabled={pending||(!playing&&!canPlay)||playing&&!rps?.sessionId} onClick={()=>void request(playing?{type:'rps.stop',sessionId:rps!.sessionId!}:{type:'rps.start'}).catch(()=>{})}>{playing?<Square size={14}/>:<Play size={14}/>} {playing?'结束小游戏':'到桌面玩一局'}<ArrowUpRight size={15}/></button>
     <p className="wardrobe-activity-note wardrobe-game-footnote">Esc 退出，恢复原来的日常。<br/>跟随当前桌面服装，赢、输和平局都有专属演出；桌面是自己角色的服装时，由图零零出演。</p>
    </>}
   </div>
  </div>
  {manage&&music&&<MusicPanel initialManage snapshot={snapshot} pending={pending} request={request} onClose={()=>setManage(false)}/>}
 </section>
}
