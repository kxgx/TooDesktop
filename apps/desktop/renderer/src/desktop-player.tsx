import { useEffect, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, Headphones, Clapperboard, ListVideo, Monitor, MoreHorizontal, Pause, Pencil, Play, Plus, SkipBack, SkipForward, Square, Trash2, Volume2, X } from 'lucide-react'
import type { Command, DesktopMode, DesktopPlaylist, Snapshot } from '../../../../packages/contracts/index.ts'
import { sameItem } from '../../../../packages/core/desktop-item.ts'
import { desktopNames, itemInfo } from './desktop-library.tsx'
import { Select } from './ui/select.tsx'
import { Modal } from './ui/dialog.tsx'
import { WallpaperPlacement } from './wallpaper-placement.tsx'
import { characterOutfits, outfitContent } from '../../../../packages/core/character-catalog.ts'
import { desktopInteraction } from '../../../../packages/core/desktop-interaction.ts'
import { InteractionMenu } from './interaction-menu.tsx'
import {MusicPanel,musicActive} from './music-mode.tsx'

type Props={mode:DesktopMode;snapshot:Snapshot;pending:boolean;run(c:Command,message?:string):void;request(c:Command,message?:string):Promise<unknown>;inert:boolean}
export function DesktopPlayer({mode,snapshot,pending,run,request,inert}:Props){
  const [musicPanel,setMusicPanel]=useState(false)
  const [open,setOpen]=useState(false),[rename,setRename]=useState<'new'|'rename'>(),[name,setName]=useState(''),[drag,setDrag]=useState<number>()
  const [options,setOptions]=useState(false),[placement,setPlacement]=useState(false)
  // The queue is a popover: Esc (wherever focus is) or a click outside it closes it, as people expect; its own
  // dialogs (rename) and pickers do not count as outside.
  const queue=useRef<HTMLElement>(null),queueButton=useRef<HTMLButtonElement>(null)
  useEffect(()=>{
    if(!open)return
    const inDialog=(target:EventTarget|null)=>target instanceof Element&&Boolean(target.closest('[aria-modal=true],dialog,.modal'))
    const key=(e:KeyboardEvent)=>{if(e.key==='Escape'&&!document.querySelector('[aria-modal=true],dialog[open]'))setOpen(false)}
    const down=(e:PointerEvent)=>{const t=e.target as Node;if(queue.current?.contains(t)||queueButton.current?.contains(t)||inDialog(e.target))return;setOpen(false)}
    window.addEventListener('keydown',key);window.addEventListener('pointerdown',down,true)
    return()=>{window.removeEventListener('keydown',key);window.removeEventListener('pointerdown',down,true)}
  },[open])
  const [interactions,setInteractions]=useState(false),interactionAnchor=useRef<HTMLDivElement>(null),interaction=desktopInteraction(snapshot)
  const state=snapshot.desktop,p=state.profiles[mode],list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!,active=state.activeMode===mode,current=itemInfo(snapshot,p.current),eventBusy=['preparing','running','restoring'].includes(snapshot.event.phase)
  const canPause=active&&!p.settings.paused&&(p.current?.kind!=='event'||eventBusy)
  useEffect(()=>{
    if(!interactions)return
    const outside=(e:PointerEvent)=>{if(!interactionAnchor.current?.contains(e.target as Node))setInteractions(false)}
    const escape=(e:KeyboardEvent)=>{if(e.key==='Escape'){setInteractions(false);interactionAnchor.current?.querySelector<HTMLButtonElement>('.desktop-interaction-button')?.focus()}}
    document.addEventListener('pointerdown',outside);document.addEventListener('keydown',escape)
    return()=>{document.removeEventListener('pointerdown',outside);document.removeEventListener('keydown',escape)}
  },[interactions])
  useEffect(()=>{setInteractions(false)},[interaction.outfitId,eventBusy,inert])
  function save(playlist:DesktopPlaylist){run({type:'desktop.playlist.save',mode,playlist})}
  function move(from:number,to:number){if(to<0||to>=list.items.length||from===to)return;const items=[...list.items],item=items.splice(from,1)[0];items.splice(to,0,item);save({...list,items})}
  const activeInfo=state.activeMode?itemInfo(snapshot,state.profiles[state.activeMode].current):undefined
  const displayAssets=mode==='tuling'?[...new Map(characterOutfits.flatMap(outfit=>outfitContent(snapshot,outfit.id).assets).map(asset=>[asset.id,asset])).values()]:snapshot.assets.filter(a=>a.kind!=='audio'&&a.source!=='sample')
  return <section className="desktop-player" aria-label={`${desktopNames[mode]}播放控制`} inert={inert}>
    {open&&<section ref={queue} className="desktop-queue" aria-label={`${desktopNames[mode]}播放列表`} onKeyDown={e=>{if(e.key==='Escape'){setOpen(false);e.stopPropagation()}}}>
      <header><div><ListVideo size={16}/><strong>{desktopNames[mode]} · 播放列表</strong></div><button className="icon-button" aria-label="关闭播放列表" onClick={()=>setOpen(false)}><X size={16}/></button></header>
      <div className="queue-list-selector"><Select aria-label="选择播放列表" value={list.id} disabled={pending} onChange={e=>run({type:'desktop.playlist.select',mode,id:e.target.value})}>{p.playlists.map(l=><option key={l.id} value={l.id}>{l.name} · {l.items.length}</option>)}</Select><button aria-label="新建播放列表" title="新建播放列表" disabled={pending} onClick={()=>{setName('');setRename('new')}}><Plus size={15}/></button><button aria-label="重命名播放列表" title="重命名播放列表" onClick={()=>{setName(list.name);setRename('rename')}}><Pencil size={15}/></button><button aria-label="删除播放列表" title="删除此列表（保留内容文件）" disabled={pending||p.playlists.length<2} onClick={()=>run({type:'desktop.playlist.delete',mode,id:list.id})}><Trash2 size={15}/></button></div>
      <div className="queue-options"><Select aria-label="播放顺序" disabled={pending} value={list.order} onChange={e=>save({...list,order:e.target.value as DesktopPlaylist['order']})}><option value="sequence">顺序循环</option><option value="shuffle">随机播放</option></Select><Select aria-label="列表切换方式" disabled={pending} value={list.timing} onChange={e=>save({...list,timing:e.target.value as DesktopPlaylist['timing']})}><option value="duration">按视频时长切换</option><option value="interval">按间隔切换</option></Select><label>静态 / 间隔<Select aria-label="列表切换间隔" disabled={pending} value={list.intervalSeconds} onChange={e=>save({...list,intervalSeconds:Number(e.target.value)})}>{[10,30,60,300,900,1800,3600,...([10,30,60,300,900,1800,3600].includes(list.intervalSeconds)?[]:[list.intervalSeconds])].sort((a,b)=>a-b).map(n=><option key={n} value={n}>{n<60?`${n}秒`:`${n/60}分钟`}</option>)}</Select></label></div>
      <div className="queue-items">{list.items.map((item,index)=>{const info=itemInfo(snapshot,item),selected=active&&sameItem(p.current,item);return <div key={item.kind+item.id} className={`queue-row ${selected?'is-playing':''}`} draggable={!pending} onDragStart={()=>setDrag(index)} onDragOver={e=>e.preventDefault()} onDrop={e=>{e.preventDefault();if(drag!==undefined)move(drag,index);setDrag(undefined)}} onDragEnd={()=>setDrag(undefined)}><span className="queue-index">{selected?<Play size={12}/>:String(index+1).padStart(2,'0')}</span><button className="queue-item" aria-label={`播放 ${info.name}`} disabled={pending||(!info.asset&&!info.revision)} onClick={()=>run({type:'desktop.play',mode,item,autoPlay:p.autoPlay})}>{info.asset&&<img src={info.asset.thumbnail} alt=""/>}<span><strong>{info.name}</strong><small>{item.kind==='event'?'互动演出 · 按剧本执行':info.asset?.kind==='video'?'动态壁纸':'静态壁纸'}</small></span></button><div className="queue-row-actions"><button aria-label={`上移 ${info.name}`} disabled={pending||index===0} onClick={()=>move(index,index-1)}><ArrowUp size={13}/></button><button aria-label={`下移 ${info.name}`} disabled={pending||index===list.items.length-1} onClick={()=>move(index,index+1)}><ArrowDown size={13}/></button><button aria-label={`移出列表 ${info.name}`} disabled={pending} onClick={()=>save({...list,items:list.items.filter((_,i)=>i!==index)})}><X size={14}/></button></div></div>})}{!list.items.length&&<div className="queue-empty"><ListVideo size={28}/><strong>把喜欢的内容加入列表</strong><span>{mode==='tuling'?'在衣橱“本套内容”中选择内容，点击“加入播放列表”。':'在“我的壁纸”中点击“加入播放列表”。'}</span></div>}</div>
      <footer><span>{list.items.length} 项 · 拖动调整顺序</span><button className="primary" disabled={pending||!list.items.length} onClick={()=>run({type:'desktop.play',mode,autoPlay:true})}><Play size={14}/>播放此列表</button></footer>{mode==='tuling'&&list.items.some(i=>i.kind==='event')&&<p className="queue-hint">互动演出会控制桌面与鼠标。Ctrl + Alt + Esc 退出并停止接播。</p>}
    </section>}
    <div className="desktop-now">{(active?current.asset:activeInfo?.asset)&&<img src={(active?current.asset:activeInfo?.asset)!.thumbnail} alt=""/>}<div><strong>{active&&eventBusy?snapshot.event.name||current.name:active?current.name:state.activeMode?`${desktopNames[state.activeMode]}正在使用`:'尚未启用桌面'}</strong><span>{active?eventBusy?snapshot.event.kind==='music'?'音乐模式进行中':'互动演出进行中':p.current?.kind==='event'?'演出已结束':p.settings.paused?'已暂停':p.autoPlay?`自动播放 · ${list.name}`:`${desktopNames[mode]} · 单项循环`:`${desktopNames[mode]}列表已独立保存`}</span></div></div>
    <div className="desktop-transport"><button className="icon-button" title="上一项" aria-label="上一项" disabled={pending||!list.items.length} onClick={()=>run({type:'desktop.next',mode,direction:'previous'})}><SkipBack size={16}/></button><button className="icon-button" aria-label={eventBusy&&active?snapshot.event.kind==='music'?'退出音乐模式':'结束演出':canPause?'暂停桌面':'播放桌面'} disabled={pending||(!p.current&&!list.items.length)} onClick={()=>active&&p.current?.kind==='event'&&!eventBusy?run({type:'desktop.play',mode,item:p.current,autoPlay:false}):eventBusy&&active?run({type:'event.cancel'}):active?run({type:'desktop.settings',mode,patch:{paused:!p.settings.paused}}):run({type:'desktop.play',mode,autoPlay:false})}>{eventBusy&&active?<Square size={18}/>:canPause?<Pause size={18}/>:<Play size={18}/>}</button><button className="icon-button" title="下一项" aria-label="下一项" disabled={pending||!list.items.length} onClick={()=>run({type:'desktop.next',mode,direction:'next'})}><SkipForward size={16}/></button></div>
    {mode==='tuling'&&<div className="desktop-interaction-anchor" ref={interactionAnchor}><button className={`desktop-interaction-button ${interactions?'selected':''}`} aria-label="打开互动菜单" aria-expanded={interactions} aria-haspopup="dialog" disabled={pending||eventBusy} onClick={()=>{setOpen(false);setInteractions(!interactions)}}><Clapperboard size={17}/><span>互动</span><b>{interaction.items.length}</b></button>{interactions&&<div className="desktop-interaction-popover"><InteractionMenu state={interaction} pending={pending} onClose={()=>setInteractions(false)} onGame={()=>{setInteractions(false);run({type:'rps.start'})}} onTrigger={eventId=>{if(!interaction.outfitId)return;setInteractions(false);run({type:'desktop.interaction.trigger',outfitId:interaction.outfitId,eventId})}}/></div>}</div>}
    {snapshot.music&&<button className={`desktop-music-button text-button ${musicActive(snapshot.music)?'selected':''}`} aria-label="音乐模式" onClick={()=>{setOpen(false);setMusicPanel(true)}}><Headphones size={17}/><span>音乐模式</span>{snapshot.music.invitation&&<i/>}</button>}
    {musicPanel&&snapshot.music&&<MusicPanel snapshot={snapshot} pending={pending} request={request} onClose={()=>setMusicPanel(false)}/>}
    {<button className="desktop-screen-button text-button" aria-label="显示器设置" title="显示设置" onClick={()=>{setOpen(false);setPlacement(true)}}><Monitor size={16}/><span>屏幕</span></button>}
    <label className="desktop-volume" title={`${desktopNames[mode]}音量`}><Volume2 size={15}/><input aria-label={`${desktopNames[mode]}音量`} type="range" min={0} max={100} key={`${mode}-${p.settings.volume}`} defaultValue={p.settings.volume} disabled={pending||eventBusy&&active} onPointerUp={e=>run({type:'desktop.settings',mode,patch:{volume:Number(e.currentTarget.value)}})} onKeyUp={e=>{if(['ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(e.key))run({type:'desktop.settings',mode,patch:{volume:Number(e.currentTarget.value)}})}}/></label>
    <button ref={queueButton} className={`desktop-queue-button ${open?'selected':''}`} aria-label="打开播放列表" aria-expanded={open} onClick={()=>setOpen(!open)}><ListVideo size={18}/><span>播放列表</span><b>{list.items.length}</b></button>
    <button className="icon-button desktop-options-button" aria-label="播放选项" title="播放选项" onClick={()=>{setOpen(false);setOptions(true)}}><MoreHorizontal size={18}/></button>
    {options&&<Modal title={`${desktopNames[mode]} · 播放选项`} className="desktop-playback-options" onClose={()=>setOptions(false)}><div className="desktop-playback-options-body">
      <label className="desktop-autoplay"><span>自动播放列表<small>{list.name} · {list.items.length} 项</small></span><input type="checkbox" aria-label="自动播放列表" checked={p.autoPlay&&active} disabled={pending||!list.items.length} onChange={e=>run({type:'desktop.autoplay',mode,enabled:e.target.checked})}/></label>
      <div className="desktop-stop-row"><span>停止当前桌面<small>结束播放，恢复系统桌面</small></span><button aria-label="停止桌面" disabled={!state.activeMode||pending} onClick={()=>{run({type:'desktop.stop'});setOptions(false)}}><Square size={14}/>停止</button></div>
    </div></Modal>}
    {placement&&<Modal title={`${desktopNames[mode]}显示设置`} className="display-placement-dialog" onClose={()=>setPlacement(false)}><WallpaperPlacement mode={mode} snapshot={snapshot} assets={displayAssets} request={request} onClose={()=>setPlacement(false)}/></Modal>}
    {rename&&<Modal title={rename==='new'?'新建播放列表':'重命名播放列表'} onClose={()=>setRename(undefined)}><form className="playlist-name-form" onSubmit={e=>{e.preventDefault();if(!name.trim())return;save(rename==='new'?{...list,id:crypto.randomUUID(),name:name.trim(),items:[]}: {...list,name:name.trim()});setRename(undefined)}}><label>列表名称<input autoFocus aria-label="播放列表名称" value={name} maxLength={60} onChange={e=>setName(e.target.value)}/></label><button className="primary" type="submit" disabled={!name.trim()||pending}>{rename==='new'?'创建列表':'保存名称'}</button></form></Modal>}
  </section>
}
