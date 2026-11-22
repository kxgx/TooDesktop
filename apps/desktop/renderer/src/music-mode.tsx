import {useEffect,useState} from 'react'
import {AudioLines,Disc3,FolderInput,Headphones,Play,Settings2,Square,X} from 'lucide-react'
import type {Asset,Command,MusicState,Snapshot} from '../../../../packages/contracts/index.ts'
import {characterOutfits,wardrobeOutfits} from '../../../../packages/core/character-catalog.ts'
import {Modal} from './ui/dialog.tsx'
import {Select} from './ui/select.tsx'
import {AssetPicker} from './asset-picker.tsx'
/**
 * A dialog, a wizard or 角色设置 is open (R027 / 调度台 11-21: the 打碟 invitation must not cover them): the invitation
 * waits until it closes. Same watch as the character stage's (dialog[open] / aria-modal), plus the two full-page flows.
 */
export function useBlockingSurface(){
 const [open,setOpen]=useState(false)
 useEffect(()=>{
  const check=()=>setOpen(!!document.querySelector('dialog[open],[role="dialog"][aria-modal="true"],[role="alertdialog"],.health-backdrop,.character-wizard,.character-settings-overlay'))
  check()
  const watch=new MutationObserver(check);watch.observe(document.body,{subtree:true,childList:true,attributes:true,attributeFilter:['open','aria-modal']})
  return ()=>watch.disconnect()
 },[])
 return open
}
export const musicActive=(state?:MusicState)=>!!state&&['preparing','playing','waiting','stopping'].includes(state.phase)
export function MusicPrompt({state,pending,request,compact=false}:{state:MusicState;pending:boolean;request(c:Command):Promise<unknown>;compact?:boolean}){
 return <section className={`music-prompt ${compact?'compact':''}`} role="status" aria-label="音乐模式提醒"><div className="music-prompt-symbol"><Headphones size={21}/></div><div className="music-prompt-copy"><strong>{state.song?'这首歌，交给图零零打碟？':'听着音乐，换个桌面节奏？'}</strong><span>{state.song||'检测到外部音频'}{state.artist?' · '+state.artist:''}<small>{state.outfitName} · 图标随节奏弹跳</small></span></div><div className="music-prompt-actions"><button className="primary" disabled={pending||!state.available||!state.outfitId} onClick={()=>void request({type:'music.start',outfitId:state.outfitId!}).catch(()=>{})}><Play size={13}/>进入</button><button className="text-button" disabled={pending} onClick={()=>void request({type:'music.dismiss'}).catch(()=>{})}>暂不</button></div></section>
}
export function MusicControls({state,pending,request,onManage}:{state:MusicState;pending:boolean;request(c:Command):Promise<unknown>;onManage?():void}){
 const active=musicActive(state)
 return <section className="music-controls"><div className="music-controls-title"><Disc3 size={24}/><div><strong>{active?'音乐模式已开启':'音乐模式'}</strong><span>{active?state.phase==='preparing'?'正在准备打碟桌面':state.phase==='waiting'?'等待歌曲继续播放':'正在跟随音乐节奏':state.available?`${state.outfitName} · 打碟视频已就绪`:'每套装扮都有自己的打碟视频'}</span></div></div>{state.song&&<p className="music-track"><AudioLines size={14}/><span>{state.song}{state.artist?' · '+state.artist:''}</span></p>}
  {state.error&&<div className="music-error" role="alert">{state.error}<button onClick={()=>void request({type:'app.copy-diagnostics'}).catch(()=>{})}>复制诊断</button></div>}
  <div className="music-controls-actions"><button className={active?'':'primary'} disabled={pending||!active&&(!state.available||!state.outfitId)} onClick={()=>void request(active?{type:'music.stop'}:{type:'music.start',outfitId:state.outfitId!}).catch(()=>{})}>{active?<Square size={14}/>:<Play size={14}/>} {active?'退出音乐模式':'进入音乐模式'}</button>{onManage&&<button className="text-button" onClick={onManage}><Settings2 size={14}/>视频与提醒</button>}</div>
  {!active&&!state.available&&<p className="music-note">{state.outfitId?'当前装扮暂未提供打碟视频。':'先在衣橱里将装扮设为桌面。'}目前已提供：{state.assignments.map(a=>characterOutfits.find(o=>o.id===a.outfitId)?.name).filter(Boolean).join('、')||'暂无'}</p>}
 </section>
}
export function MusicPanel({snapshot,pending,request,onClose,initialManage=false}:{snapshot:Snapshot;pending:boolean;request(c:Command):Promise<unknown>;onClose():void;initialManage?:boolean}){
 const state=snapshot.music!,[manage,setManage]=useState(initialManage),[outfit,setOutfit]=useState(state.outfitId||snapshot.desktop.selectedOutfitId),[pick,setPick]=useState(false),id=state.assignments.find(x=>x.outfitId===outfit)?.assetId,asset=snapshot.assets.find(a=>a.id===id)
 return <Modal title="音乐模式" className="music-panel" onClose={onClose}><MusicControls state={state} pending={pending} request={request} onManage={()=>setManage(!manage)}/><div className="music-preference"><label><span>播放音乐时提醒我<small>只读取系统播放的声音，不使用麦克风，不保存音频。</small></span><input type="checkbox" aria-label="播放音乐时提醒我" checked={state.enabled} disabled={pending} onChange={e=>void request({type:'music.settings',enabled:e.target.checked}).catch(()=>{})}/></label>{state.monitor==='unavailable'&&<p className="music-note">暂时无法读取系统声音，将在音频设备可用后重试。<button className="text-button" onClick={()=>void request({type:'app.copy-diagnostics'}).catch(()=>{})}>复制诊断</button></p>}</div>
  {manage&&<section className="music-bindings"><header><strong>装扮的打碟视频</strong><Select aria-label="选择音乐视频的装扮" value={outfit} onChange={e=>setOutfit(e.target.value)}>{wardrobeOutfits().map(o=><option value={o.id} key={o.id}>{o.name}{state.assignments.some(a=>a.outfitId===o.id)?' · 已提供':''}</option>)}</Select></header><div className="music-bound-media">{asset?<><img src={asset.thumbnail} alt=""/><div><strong>{characterOutfits.find(o=>o.id===outfit)?.name} · 打碟</strong><small>{asset.width} × {asset.height} · {((asset.durationMs||0)/1000).toFixed(1)}秒 · 循环播放</small></div></>:<p className="music-note">这套装扮还没有打碟视频。</p>}</div><div className="music-controls-actions"><button disabled={pending||musicActive(state)} onClick={()=>setPick(true)}><FolderInput size={14}/>{asset?'更换视频':'添加视频'}</button>{asset&&<button className="text-button" disabled={pending||musicActive(state)} onClick={()=>void request({type:'music.assign',outfitId:outfit,assetId:null}).catch(()=>{})}>移除绑定</button>}</div><p className="music-note">仅更换这套装扮的音乐视频，不加入日常播放列表。</p></section>}
  {pick&&<AssetPicker title="选择打碟视频" confirm="用这个视频" assets={snapshot.assets} kinds={['video']} onPick={async([choice])=>{await request({type:'music.assign',outfitId:outfit,assetId:choice.asset.id});setPick(false)}} onClose={()=>setPick(false)}/>}
 </Modal>
}
