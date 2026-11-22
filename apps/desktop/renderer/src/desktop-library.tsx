import { characterOutfits, visibleCharacterOutfits, outfitContent, wardrobeOutfits } from '../../../../packages/core/character-catalog.ts'
import { useEffect, useState } from 'react'
import { Check, Clapperboard, Film, Image, Play, Plus, Search, X } from 'lucide-react'
import type { Asset, Command, DesktopItem, DesktopMode, EventDraft, Snapshot } from '../../../../packages/contracts/index.ts'
import { Modal } from './ui/dialog.tsx'
import { friendlyAssetName } from './asset-name.ts'
import { CharacterWardrobe } from './character-wardrobe.tsx'
import { OutfitManager } from './outfit-manager.tsx'
import { CustomOutfitDialog } from './custom-outfit.tsx'
import { CharacterBar } from './character-bar.tsx'
import { CharacterEditor, type CharacterSection } from './character-editor.tsx'
import { CharacterWizard } from './character-wizard.tsx'
import { sameItem } from '../../../../packages/core/desktop-item.ts'
import {desktopInteraction} from '../../../../packages/core/desktop-interaction.ts'

export const desktopNames = {wallpaper:'我的壁纸',tuling:'图零零桌面'}
export function itemInfo(snapshot:Snapshot,item:DesktopItem|null) {
  const revision=item?.kind==='event'?snapshot.published.find(r=>r.spec.id===item.id):undefined
  const asset=snapshot.assets.find(a=>a.id===(revision?.spec.assetId||item?.id))
  let dailyName:string|undefined
  if(item?.kind==='asset')for(const outfit of characterOutfits){
    const index=outfit.eventIds.findIndex(id=>snapshot.published.some(r=>r.spec.id===id&&(r.spec.videoClips?r.spec.videoClips.some(c=>c.assetId===item.id):r.spec.assetId===item.id)))
    if(index>=0&&outfit.dailyNames[index]){dailyName=`${outfit.name} · ${outfit.dailyNames[index]}`;break}
  }
  return {asset,revision,name:revision?.spec.name||dailyName||(asset?friendlyName(asset):'')||'内容已移除'}
}
/** File names like a UUID or a camera timestamp mean nothing to people: show what it is and when it was added. */
const friendlyName=friendlyAssetName
type Props={mode:DesktopMode;/** Open the active character's settings at this section (R027; nonce = a new request). */openCharacter?:{section:CharacterSection;nonce:number};snapshot:Snapshot;pending:boolean;run(c:Command,message?:string):void;request(c:Command,message?:string):Promise<unknown>;onPreview(a:Asset):void;onEdit(d?:EventDraft):void;onAddVideo?():void}
export function DesktopLibrary({mode,openCharacter,snapshot,pending,run,request,onPreview,onEdit,onAddVideo}:Props) {
  const [filter,setFilter]=useState('all'),[query,setQuery]=useState(''),[selected,setSelected]=useState<DesktopItem|null>(null)
  const [manage,setManage]=useState(false),[tab,setTab]=useState<'asset'|'event'>('asset'),[addingOutfit,setAddingOutfit]=useState(false)
  const [picks,setPicks]=useState<Record<string,DesktopItem>>({})
  const [outfitTarget,setOutfitTarget]=useState<string|null>(null)
  /** R027: 角色设置 (or 新建角色) over the home page; the shell and player stay. */
  const [settingsFor,setSettingsFor]=useState<{id:string;section:CharacterSection}|'new'|null>(null)
  /** R027 创建角色: a new character, or a draft picked up where it stopped. */
  const [creating,setCreating]=useState<{continueId?:string}|null>(null)
  useEffect(()=>{if(openCharacter&&mode==='tuling')setSettingsFor({id:snapshot.characters?.active??'tuling',section:openCharacter.section})},[openCharacter?.nonce]) // eslint-disable-line react-hooks/exhaustive-deps
  const state=snapshot.desktop,p=state.profiles[mode],list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!,character=mode==='tuling'
  const target=outfitTarget??(p.settings.wallpaperLayout==='duplicate'?'all':snapshot.displays.find(d=>d.id===p.settings.wallpaperDisplayId)?.id||snapshot.displays.find(d=>d.primary)?.id||snapshot.displays[0]?.id||'')
  const published=snapshot.published.filter((r,i,all)=>all.findIndex(v=>v.spec.id===r.spec.id)===i)
  // The wardrobe shows the active character's outfits (图零零: the curated ones and those added for her).
  const characterId=snapshot.characters?.active??'tuling',outfits=wardrobeOutfits(characterId)
  const outfit=outfits.find(o=>o.id===state.selectedOutfitId)||outfits[0]||visibleCharacterOutfits[0],content=outfitContent(snapshot,outfit.id)
  // 我的壁纸 lists all of the user's own pictures and videos (imported, AI results) even when they are also in 图零零's
  // day or an event — one video can be used in several places; built-in outfit content stays in 图零零桌面.
  const assets=character?content.assets:snapshot.assets.filter(a=>a.kind!=='audio'&&a.source!=='sample')
  const items:DesktopItem[]=character&&tab==='event'?content.published.map(r=>({kind:'event',id:r.spec.id})):assets.filter(a=>filter==='all'||(filter==='generated'?a.source==='generated':a.kind===filter)).map(a=>({kind:'asset',id:a.id}))
  const visible=items.filter(i=>itemInfo(snapshot,i).name.toLowerCase().includes(query.toLowerCase())),detail=selected?itemInfo(snapshot,selected):undefined
  function add(item:DesktopItem){if(list.items.some(i=>sameItem(i,item)))return;run({type:'desktop.playlist.save',mode,playlist:{...list,items:[...list.items,item]}},`已加入“${list.name}”`)}
  const bar=character&&<CharacterBar snapshot={snapshot} request={request} onNew={()=>setCreating({})} onContinue={id=>setCreating({continueId:id})} onOpen={(id,section)=>setSettingsFor({id,section})}/>
  const editing=settingsFor&&settingsFor!=='new'?snapshot.characters?.characters.find(c=>c.id===settingsFor.id):undefined
  const settingsPage=settingsFor&&<div className="character-settings-overlay"><CharacterEditor key={settingsFor==='new'?'new':settingsFor.id} snapshot={snapshot} request={request} builtin={settingsFor!=='new'&&settingsFor.id==='tuling'} initial={editing} initialSection={settingsFor==='new'?'basic':settingsFor.section} onClose={()=>setSettingsFor(null)} onRemake={id=>{setSettingsFor(null);setCreating({continueId:id})}}/></div>
  const wizardPage=creating&&<CharacterWizard key={creating.continueId??'new'} snapshot={snapshot} request={request} continueId={creating.continueId} onClose={()=>setCreating(null)} onFinished={(_id,chat)=>{if(chat)window.dispatchEvent(new CustomEvent('too:page',{detail:'chat'}))}}/>
  if(character&&!outfits.length){
    const name=snapshot.characters?.list.find(c=>c.id===characterId)?.name??''
    return <div className="character-library with-bar">{bar}<div className="wardrobe-empty-character">
      <strong>{name}还没有服装</strong><span>用一张 TA 的全身图片，就能做成第一套服装。</span>
      <button className="primary" onClick={()=>setAddingOutfit(true)}><Plus size={14}/>添加服装</button>
    </div>{addingOutfit&&<CustomOutfitDialog snapshot={snapshot} request={request} characterId={characterId} onClose={()=>setAddingOutfit(false)}/>}{settingsPage}{wizardPage}</div>
  }
  if(character){
    const allEntries=items.map(item=>({...itemInfo(snapshot,item),item,added:list.items.some(i=>sameItem(i,item)),current:state.activeMode===mode&&sameItem(p.current,item)}))
    const entries=allEntries.filter(entry=>entry.name.toLowerCase().includes(query.toLowerCase()))
    const pickKey=outfit.id+':'+tab,chosen=allEntries.find(e=>sameItem(e.item,picks[pickKey]||null))||allEntries[0]
    const busy=['preparing','running','restoring'].includes(snapshot.event.phase)
    const applied=desktopInteraction(snapshot).outfitId===outfit.id&&p.current?.kind==='asset'&&content.assets.some(a=>a.id===p.current?.id)&&list.items.length===content.assets.length&&list.items.every((item,index)=>item.kind==='asset'&&item.id===content.assets[index].id)&&(target==='all'?p.settings.wallpaperLayout==='duplicate':p.settings.wallpaperLayout==='single'&&p.settings.wallpaperDisplayId===target)
    return <div className="character-library with-bar">
      {bar}
      <CharacterWardrobe snapshot={snapshot} request={request} applied={applied} favorites={state.favoriteOutfitIds} onFavorite={(outfitId,favorite)=>run({type:'desktop.outfit.favorite',outfitId,favorite})} counts={Object.fromEntries(characterOutfits.map(o=>{const c=outfitContent(snapshot,o.id);return [o.id,{asset:c.assets.length,event:c.published.length}]}))} outfit={outfit} entries={entries} chosen={chosen} tab={tab} query={query} pending={pending} playDisabled={pending||busy} displays={snapshot.displays} target={target} onTarget={setOutfitTarget} onApplyOutfit={()=>run({type:'desktop.outfit.apply',outfitId:outfit.id,target:target==='all'?{scope:'duplicate'}:{scope:'single',displayId:target}},`已设为桌面：${outfit.name} · ${content.assets.length} 个日常`)} onQuery={setQuery} onTab={value=>{setTab(value);setQuery('')}} onChoose={item=>setPicks(previous=>({...previous,[pickKey]:item}))} onSelect={outfitId=>{setQuery('');run({type:'desktop.outfit.select',outfitId})}} onPlay={item=>run({type:'desktop.play',mode,item,autoPlay:false})} onAdd={add} onPreview={onPreview} onEdit={entry=>entry.revision&&onEdit(entry.revision.spec)} onManage={()=>setManage(true)} onAddVideo={()=>onAddVideo?.()}/>
      {manage&&<OutfitManager snapshot={snapshot} request={request} onClose={()=>setManage(false)}/>}
      {settingsPage}
      {wizardPage}
    </div>
  }
  return <div className="desktop-library">
    <header className="desktop-heading"><div><h1>{desktopNames[mode]}<i/></h1><p>静态画面、动态影像，按你的节奏播放。</p></div><div><span className="desktop-mode-status">{state.activeMode===mode?'正在使用':'未启用'}</span></div></header>
    <div className="desktop-collection-toolbar"><div className="tabs" role="tablist" aria-label="壁纸类型">{[['all','全部'],['video','动态壁纸'],['image','静态壁纸'],['generated','AI 生成']].map(([id,name])=><button key={id} role="tab" aria-selected={filter===id} className={filter===id?'selected':''} onClick={()=>setFilter(id)}>{name}</button>)}</div><label className="search-field"><Search size={14}/><input aria-label="搜索桌面内容" placeholder="搜索内容" value={query} onChange={e=>setQuery(e.target.value)}/>{query&&<button aria-label="清除搜索" onClick={()=>setQuery('')}><X size={12}/></button>}</label></div>
    <section className="desktop-cover-grid" aria-label="普通壁纸库">{visible.map(item=>{const info=itemInfo(snapshot,item),active=state.activeMode===mode&&sameItem(p.current,item),added=list.items.some(i=>sameItem(i,item));return <article className={`desktop-cover ${active?'is-current':''}`} key={item.kind+item.id}>
      <button className="desktop-cover-image" aria-label={`查看 ${info.name}`} onClick={()=>setSelected(item)}>{info.asset&&<img src={info.asset.thumbnail} alt=""/>}<span className="desktop-cover-kind">{item.kind==='event'?<Clapperboard size={12}/>:info.asset?.kind==='video'?<Film size={12}/>:<Image size={12}/>} {item.kind==='event'?'互动演出':info.asset?.kind==='video'?'动态':'静态'}</span>{active&&<span className="desktop-cover-active"><Check size={12}/>使用中</span>}</button>
      <div className="desktop-cover-info"><button className="desktop-cover-title" title={info.name} onClick={()=>setSelected(item)}>{info.name}</button></div><div className="desktop-cover-footer"><span>{item.kind==='event'?`${((info.revision?.spec.durationMs||0)/1000).toFixed(1)}秒 · 桌面互动`:info.asset?`${info.asset.width} × ${info.asset.height}`:''}</span><span className="desktop-cover-actions"><button className="text-button" aria-label={`${added?'已在播放列表':'加入播放列表'} ${info.name}`} title={added?'已在当前播放列表里':'加入当前播放列表，按顺序轮播'} disabled={added||pending} onClick={()=>add(item)}>{added?<><Check size={12}/>已在播放列表</>:<><Plus size={12}/>加入播放列表</>}</button><button className="text-button strong" disabled={pending} onClick={()=>run({type:'desktop.play',mode,item,autoPlay:false})}><Play size={12}/>{item.kind==='event'?'播放演出':'设为桌面'}</button></span></div>
    </article>})}</section>
    {!visible.length&&<div className="empty-state"><Film size={30}/><h3>{query?'没有找到相关内容':'还没有内容'}</h3><p>点击右上角“导入壁纸”，添加图片或视频。</p></div>}
    {selected&&detail&&<Modal title={detail.name} onClose={()=>setSelected(null)} className="desktop-detail-dialog">{detail.asset&&<button className="desktop-detail-preview" onClick={()=>{setSelected(null);onPreview(detail.asset!)}}><img src={detail.asset.thumbnail} alt={detail.name}/><span><Play size={15}/>预览视频与素材</span></button>}<p className="desktop-dialog-note">{selected.kind==='event'?'互动演出按剧本操作桌面和鼠标。Ctrl + Alt + Esc 可随时结束。':'日常壁纸循环播放，不执行桌面动作。'}</p><div className="desktop-dialog-actions"><button onClick={()=>add(selected)} disabled={pending||list.items.some(i=>sameItem(i,selected))}><Plus size={14}/>加入播放列表</button>{detail.revision&&<button onClick={()=>{setSelected(null);onEdit(detail.revision!.spec)}}>编辑演出</button>}<button className="primary" disabled={pending} onClick={()=>{run({type:'desktop.play',mode,item:selected,autoPlay:false});setSelected(null)}}><Play size={14}/>{selected.kind==='event'?'播放演出':'设为桌面'}</button></div></Modal>}
  </div>
}
