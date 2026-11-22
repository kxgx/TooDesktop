import { useEffect, useRef, useState } from 'react'
import { ArrowRight, ArrowUpRight, ChevronLeft, ChevronRight, Heart, Check, Clapperboard, Film, Image, Monitor, PanelRightClose, Play, Plus, Search, Settings2, Shirt, X } from 'lucide-react'
import { isCustomOutfit, wardrobeOutfits, type CharacterOutfit } from '../../../../packages/core/character-catalog.ts'
import { CustomOutfitDialog, CustomOutfitStage } from './custom-outfit.tsx'
import type { Asset, Command, DesktopItem, PublishedEvent, Snapshot, WallpaperDisplay } from '../../../../packages/contracts/index.ts'
import { sameItem } from '../../../../packages/core/desktop-item.ts'
import { CharacterStage } from './character-stage.tsx'
import { characterArt,characterCoverStyle } from './character-art.ts'
import { Select } from './ui/select.tsx'
import { wardrobeStyle } from './wardrobe-style.ts'
import {WardrobeActivityPanel,WardrobeShortcuts,type WardrobeActivity} from './wardrobe-activities.tsx'
import { AssetPicker } from './asset-picker.tsx'
import './character-wardrobe.css'
import './wardrobe-hub.css'

export type CharacterEntry={item:DesktopItem;name:string;asset?:Asset;revision?:PublishedEvent;added:boolean;current:boolean}
type Props={favorites:string[];counts:Record<string,{asset:number;event:number}>;onFavorite(id:string,favorite:boolean):void;outfit:CharacterOutfit;entries:CharacterEntry[];chosen?:CharacterEntry;tab:'asset'|'event';query:string;pending:boolean;playDisabled:boolean;displays:WallpaperDisplay[];target:string;onTarget(value:string):void;onApplyOutfit():void;onQuery(value:string):void;onTab(value:'asset'|'event'):void;onChoose(item:DesktopItem):void;onSelect(id:string):void;onPlay(item:DesktopItem):void;onAdd(item:DesktopItem):void;onPreview(asset:Asset):void;onEdit(entry:CharacterEntry):void;onManage():void;onAddVideo():void}
const pageSize=9

/** Presentation state stays local; only explicit actions invoke desktop commands. */
export function CharacterWardrobe({favorites,counts,onFavorite,outfit,entries,chosen,tab,query,pending,playDisabled,displays,target,onTarget,onApplyOutfit,onQuery,onTab,onChoose,onSelect,onPlay,onAdd,onPreview,onEdit,onManage,onAddVideo,snapshot,request,applied}:Props&{snapshot:Snapshot;request(c:Command):Promise<unknown>;applied:boolean}){
 const [search,setSearch]=useState(''),[series,setSeries]=useState('all'),[page,setPage]=useState(1)
 const [drawerOpen,setDrawerOpen]=useState(true),[panel,setPanel]=useState<'closet'|'content'>('closet'),[searchOpen,setSearchOpen]=useState(false)
 const [activity,setActivity]=useState<WardrobeActivity|null>(null),[outfitDialog,setOutfitDialog]=useState<'new'|CharacterOutfit|null>(null)
 /** R027: 本套内容 has two groups — what the desktop plays and how she looks in the chat. */
 const [group,setGroup]=useState<'desktop'|'chat'>('desktop')
 const characterId=snapshot.characters?.active??'tuling',allOutfits=wardrobeOutfits(characterId)
 const drawerToggle=useRef<HTMLButtonElement>(null),searchInput=useRef<HTMLInputElement>(null),searchToggle=useRef<HTMLButtonElement>(null)
 const seriesNames=[...new Set(allOutfits.map(o=>o.series))]
 const filtered=allOutfits.filter(o=>(series==='all'||o.series===series)&&(o.name+' '+o.series).toLowerCase().includes(search.trim().toLowerCase()))
 const pages=Math.max(1,Math.ceil(filtered.length/pageSize)),currentPage=Math.min(page,pages),start=(currentPage-1)*pageSize
 const visible=filtered.slice(start,start+pageSize)
 const pageNumbers=Array.from({length:Math.min(5,pages)},(_,i)=>Math.min(Math.max(1,currentPage-2),Math.max(1,pages-4))+i)
 useEffect(()=>setPage(1),[search,series])
 useEffect(()=>setPage(p=>Math.min(p,pages)),[pages])
 useEffect(()=>{if(searchOpen)searchInput.current?.focus()},[searchOpen,panel])
 const selectedCounts=counts[outfit.id]||{asset:0,event:0}
 function showPanel(value:'closet'|'content'){setActivity(null);setPanel(value);setDrawerOpen(true);setSearchOpen(false)}
 function backToCloset(){const previous=activity;setActivity(null);setPanel('closet');requestAnimationFrame(()=>document.querySelector<HTMLButtonElement>(`[aria-label="${previous==='music'?'听首歌':'玩个小游戏'}"]`)?.focus())}
 function closeSearch(){setSearchOpen(false);if(panel==='closet')setSearch('');else onQuery('');searchToggle.current?.focus()}
 function closeDrawer(){setDrawerOpen(false);requestAnimationFrame(()=>drawerToggle.current?.focus())}
 return <section className="character-showroom" data-drawer-open={drawerOpen} data-panel={panel} aria-label={`图零零角色主页 · ${outfit.name}`}>
  {/* R061: the user's own outfits turn on the same 3D stage as 图零零's (a missing picture keeps the flat page with its notice). */}{isCustomOutfit(outfit)&&!outfit.cover?<CustomOutfitStage outfit={outfit} ownerName={snapshot.characters?.list.find(c=>c.id===characterId)?.name} favorites={favorites} pending={pending} onFavorite={onFavorite} onEdit={()=>setOutfitDialog(outfit)}/>:<CharacterStage outfit={outfit} drawerOpen={drawerOpen} favorites={favorites} pending={pending} onFavorite={onFavorite} {...(isCustomOutfit(outfit)?{ownerName:snapshot.characters?.list.find(c=>c.id===characterId)?.name??'图零零',onEdit:()=>setOutfitDialog(outfit)}:{})}/>}
  <button ref={drawerToggle} className="wardrobe-drawer-toggle text-button" aria-expanded={drawerOpen} aria-controls="character-wardrobe-drawer" onClick={()=>setDrawerOpen(true)}><Shirt size={15}/>打开衣橱</button>
  <div className="character-content-peek"><button className="character-content-open text-button" onClick={()=>showPanel('content')}>本套内容<ArrowRight size={14}/></button></div>
  <div className="wardrobe-desktop-action" data-empty={!selectedCounts.asset} aria-label="装扮桌面设置">
   <div className="wardrobe-desktop-target"><Select aria-label="装扮展示屏幕" leadingIcon={<Monitor size={15}/>} value={target} disabled={pending} onChange={e=>onTarget(e.target.value)}>{displays.map(d=><option key={d.id} value={d.id}>{d.primary?'主屏幕':`屏幕 ${d.index}`} · {d.name}</option>)}<option value="all">全部屏幕 · 同步播放</option>{target!=='all'&&!displays.some(d=>d.id===target)&&<option value={target} disabled>屏幕已断开</option>}</Select></div>
   <button className="primary wardrobe-set-desktop" data-applied={applied} aria-label="将本套日常设为桌面" disabled={applied||playDisabled||!selectedCounts.asset||!displays.length||(target!=='all'&&!displays.some(d=>d.id===target))} title={selectedCounts.asset?'替换当前图零零播放列表，按顺序播放本套全部日常':'这套装扮暂无日常壁纸，当前播放列表保持不变'} onClick={onApplyOutfit}><span>{applied?'已设为桌面':pending?'正在设为桌面…':'设为桌面'}</span>{applied?<Check size={15}/>:<ArrowUpRight size={15}/>}</button>
   <p aria-live="polite">{applied?'当前正在播放这套装扮的日常。':selectedCounts.asset?`将本套 ${selectedCounts.asset} 个日常加入播放列表，替换原来的日常。`:snapshot.eventPackage?.builtin?`首次启动，正在准备内置日常（${Math.round(snapshot.eventPackage.progress*100)}%），几分钟后就能设为桌面。`:'这套装扮暂无日常，当前桌面保持不变。'}</p>
  </div>
  <aside className="wardrobe-rail" id="character-wardrobe-drawer" aria-label="衣橱与本套内容" inert={!drawerOpen} aria-hidden={!drawerOpen} onKeyDown={e=>{if(e.key==='Escape'&&!e.defaultPrevented){e.stopPropagation();if(activity)backToCloset();else if(searchOpen)closeSearch();else closeDrawer()}}}>
   <header className="wardrobe-rail-header" hidden={!!activity}>
    <div className="wardrobe-panel-tabs" role="tablist" aria-label="衣橱面板">{(['closet','content'] as const).map(value=><button key={value} role="tab" aria-selected={panel===value} aria-controls={`wardrobe-panel-${value}`} id={`wardrobe-panel-tab-${value}`} onClick={()=>showPanel(value)}>{value==='closet'?'衣橱':'本套内容'}</button>)}</div>
    <button ref={searchToggle} className="icon-button wardrobe-search-toggle" aria-label={panel==='closet'?'搜索衣橱':'搜索本套内容'} title={panel==='closet'?'搜索衣橱':'搜索本套内容'} aria-expanded={searchOpen} onClick={()=>searchOpen?closeSearch():setSearchOpen(true)}><Search size={14}/>{(panel==='closet'?search:query)&&<i/>}</button>
    <button className="icon-button wardrobe-collapse" aria-label="收起侧栏" title="收起侧栏" onClick={closeDrawer}><PanelRightClose size={15}/></button>
   </header>
   <section className="wardrobe-gallery" id="wardrobe-panel-closet" role="tabpanel" aria-labelledby="wardrobe-panel-tab-closet" hidden={!!activity||panel!=='closet'}>
    <div className="wardrobe-filter-slot">{searchOpen&&panel==='closet'?<label className="wardrobe-search"><Search size={14}/><input ref={searchInput} aria-label="搜索装扮" placeholder="搜索装扮或系列" value={search} onChange={e=>setSearch(e.target.value)}/><button aria-label="关闭装扮搜索" onClick={closeSearch}><X size={14}/></button></label>:<div className="wardrobe-filters"><Select aria-label="装扮系列" value={series} onChange={e=>setSeries(e.target.value)}><option value="all">全部系列</option>{seriesNames.map(name=><option key={name} value={name}>{name}系列</option>)}</Select><span className="wardrobe-count">{allOutfits.length} 套装扮</span><button className="text-button wardrobe-add-outfit" aria-label="添加自己的装扮" title="用一张图片添加自己的装扮" disabled={pending} onClick={()=>setOutfitDialog('new')}><Plus size={13}/>添加</button></div>}</div>
    <div className="wardrobe-scroll"><div className="wardrobe-grid" data-empty={!visible.length}>{visible.map(o=><article className="wardrobe-tile" key={o.id} data-wardrobe-palette={wardrobeStyle(o).palette}>
     <button className="wardrobe-pick" aria-label={`${o.name}装扮`} aria-pressed={outfit.id===o.id} disabled={pending} onClick={()=>onSelect(o.id)}><span className="wardrobe-art"><span className="wardrobe-figure"><img src={characterArt(o).cover} style={characterCoverStyle(o)} alt=""/></span></span><strong title={o.name}>{o.name}</strong></button>
     <button className="wardrobe-favorite" aria-label={`${favorites.includes(o.id)?'取消收藏':'收藏'}${o.name}`} aria-pressed={favorites.includes(o.id)} disabled={pending} onClick={()=>onFavorite(o.id,!favorites.includes(o.id))}><Heart size={14}/></button>
    </article>)}</div>{!visible.length&&<div className="wardrobe-empty"><Shirt size={24}/><p>没有符合条件的装扮</p><span>试试其他关键词或系列。</span><button className="text-button" onClick={()=>{setSearch('');setSeries('all')}}>清除筛选</button></div>}</div>
    <footer className="wardrobe-pagination"><span aria-live="polite">{filtered.length?`${start+1}–${Math.min(start+pageSize,filtered.length)}`:'0'} / {filtered.length}</span><nav aria-label="衣橱分页"><button aria-label="上一页装扮" disabled={currentPage===1} onClick={()=>setPage(currentPage-1)}><ChevronLeft size={14}/></button><span className="wardrobe-page-numbers">{pageNumbers.map(n=><button key={n} aria-label={`第 ${n} 页装扮`} aria-current={n===currentPage?'page':undefined} onClick={()=>setPage(n)}>{n}</button>)}</span><button aria-label="下一页装扮" disabled={currentPage===pages} onClick={()=>setPage(currentPage+1)}><ChevronRight size={14}/></button></nav></footer>
   </section>
   <section className="character-content" id="wardrobe-panel-content" role="tabpanel" aria-labelledby="wardrobe-panel-tab-content" hidden={!!activity||panel!=='content'} aria-label="装扮对应内容" data-count={entries.length}>
    <div className="character-content-groups" role="tablist" aria-label="本套内容分组">{(['desktop','chat'] as const).map(g=><button key={g} role="tab" aria-selected={group===g} onClick={()=>setGroup(g)}>{g==='desktop'?'桌面形象':'聊天形象'}</button>)}</div>
    {group==='chat'?<ChatLook snapshot={snapshot} request={request} characterId={characterId} outfit={outfit} pending={pending}/>:<>
    <div className="character-content-heading"><strong title={outfit.name}>{outfit.name}</strong><span className="character-content-actions"><button className="text-button" title="从素材库或电脑选择视频，加入本套日常" aria-label="添加视频到本套装扮" disabled={pending} onClick={()=>{onTab('asset');onAddVideo()}}><Plus size={13}/>添加视频</button><button className="text-button" title="管理内容" aria-label="管理内容" onClick={onManage}><Settings2 size={13}/>管理</button></span></div>
    <div className="character-content-filter">{searchOpen&&panel==='content'?<label className="wardrobe-search"><Search size={14}/><input ref={searchInput} aria-label="搜索桌面内容" placeholder="搜索本套内容" value={query} onChange={e=>onQuery(e.target.value)}/><button aria-label="关闭内容搜索" onClick={closeSearch}><X size={14}/></button></label>:<div className="character-tabs" role="tablist" aria-label="图零零内容">{(['asset','event'] as const).map(kind=><button key={kind} role="tab" aria-selected={tab===kind} aria-controls="character-content-items" id={`character-tab-${kind}`} onClick={()=>onTab(kind)}>{kind==='asset'?'日常壁纸':'互动演出'}<small>{selectedCounts[kind]}</small></button>)}</div>}</div>
    <div id="character-content-items" className="character-content-items" role="tabpanel" aria-label={tab==='asset'?'日常壁纸内容':'互动演出内容'}>
     {entries.map(entry=><button className="character-content-item" key={entry.item.kind+entry.item.id} aria-pressed={!!chosen&&sameItem(chosen.item,entry.item)} aria-label={`选择 ${entry.name}`} onClick={()=>onChoose(entry.item)}><span className="character-content-thumb">{entry.asset?<img src={entry.asset.thumbnail} alt=""/>:<Clapperboard size={20}/>}</span><span className="character-item-copy"><strong title={entry.name}>{entry.name}</strong><small>{entry.item.kind==='event'?<Clapperboard size={11}/>:entry.asset?.kind==='image'?<Image size={11}/>:<Film size={11}/>} {entry.current?'使用中':entry.item.kind==='event'?`${((entry.revision?.spec.durationMs||0)/1000).toFixed(1)} 秒 · 互动`:entry.asset?.kind==='image'?'静态壁纸':'动态 · 循环播放'}</small></span>{!!chosen&&sameItem(chosen.item,entry.item)&&<Check size={13}/>}</button>)}
     {!entries.length&&<div className="character-content-empty"><Clapperboard size={24}/><strong>{query?'没有找到相关内容':`暂无${tab==='asset'?'日常壁纸':'互动演出'}`}</strong><span>{query?'试试其他关键词。':tab==='asset'?'添加电脑里的视频，或分配已有素材。':'为这套装扮分配已有素材或作品。'}</span>{query?<button className="text-button" onClick={()=>onQuery('')}>清除搜索<ArrowRight size={13}/></button>:<>{tab==='asset'&&<button className="text-button" disabled={pending} onClick={onAddVideo}><Plus size={13}/>添加视频</button>}<button className="text-button" onClick={onManage}>管理内容<ArrowRight size={13}/></button></>}</div>}
    </div>
    {chosen&&<footer className="character-selection">
     <div className="character-selection-heading"><div className="character-selection-name"><small>已选择</small><strong title={chosen.name}>{chosen.name}</strong></div>{chosen.asset&&<button className="character-preview-button text-button" aria-label="预览素材" onClick={()=>onPreview(chosen.asset!)}><Play size={12}/>预览</button>}</div>
     <button className="primary character-apply" disabled={playDisabled} onClick={()=>onPlay(chosen.item)}><span>{tab==='event'?'播放演出':'播放此壁纸'}</span><ArrowUpRight size={15}/></button>
     <div className="character-secondary-actions"><button className="text-button character-add" disabled={pending||chosen.added} onClick={()=>onAdd(chosen.item)}>{chosen.added?<Check size={13}/>:<Plus size={13}/>} {chosen.added?'已在播放列表':'加入播放列表'}</button>{chosen.revision&&<button className="text-button" disabled={pending} onClick={()=>onEdit(chosen)}>编辑演出</button>}</div>
     <p className="character-selection-note">{tab==='event'?'按剧本操作桌面与鼠标 · Ctrl + Alt + Esc 结束':'循环播放，仅更换壁纸画面'}</p>
    </footer>}
    </>}
   </section>
   {activity&&<WardrobeActivityPanel key={activity} activity={activity} snapshot={snapshot} pending={pending} request={request} onBack={backToCloset}/>}
   <WardrobeShortcuts activity={activity} onOpen={value=>{setActivity(value);setSearchOpen(false)}}/>
  </aside>
  {outfitDialog&&<CustomOutfitDialog snapshot={snapshot} request={request} characterId={characterId} editing={outfitDialog==='new'?undefined:outfitDialog} onClose={()=>setOutfitDialog(null)}/>}
 </section>
}

/**
 * 聊天形象 (R027): the outfit's own idle video for the chat page. Without one the chat shows her general idle videos
 * or her picture. 图零零 keeps her built-in chat videos for now.
 */
function ChatLook({snapshot,request,characterId,outfit,pending}:{snapshot:Snapshot;request(c:Command,message?:string):Promise<unknown>;characterId:string;outfit:CharacterOutfit;pending:boolean}){
 const [picking,setPicking]=useState(false),[error,setError]=useState('')
 const idle=snapshot.characters?.outfitLooks?.[outfit.id]?.idle??[]
 const video=idle.map(id=>snapshot.assets.find(a=>a.id===id)).find(Boolean)
 const record=snapshot.characters?.characters.find(c=>c.id===characterId)
 const name=characterId==='tuling'?'图零零':record?.name??'TA'
 async function set(ids:string[]){setError('');try{await request({type:'character.outfit.look',id:characterId,outfitId:outfit.id,look:{idle:ids}},ids.length?'已设为这套服装的聊天形象':'已去掉这套服装的待机视频')}catch(e){setError(e instanceof Error?e.message:String(e))}}
 const fallback=characterId==='tuling'?'图零零内置的聊天视频':record?.clips.idle.length?`${name}通用的待机视频`:'这套服装的立绘'
 return <div className="character-chat-look">
  <p className="character-chat-look-note">没有待机视频时，聊天页显示{fallback}。</p>
  {video?<div className="character-chat-look-video"><img src={video.thumbnail} alt=""/><span><strong title={video.name}>{video.name}</strong><small>{((video.durationMs||0)/1000).toFixed(1)} 秒 · 待机循环</small></span></div>
   :idle.length?<p className="character-chat-look-note">原来的待机视频已被删除。</p>:null}
  {error&&<p className="character-error" role="alert">{error}</p>}
  <div className="character-chat-look-actions">
   {<button className="primary" disabled={pending} onClick={()=>setPicking(true)}><Film size={14}/>{video?'换一段待机视频':'选择待机视频'}</button>}
   {!!idle.length&&<button className="text-button" disabled={pending} onClick={()=>void set([])}>不用了</button>}
  </div>
  {picking&&<AssetPicker title="选择待机视频" confirm="设为聊天形象" kinds={['video']} assets={snapshot.assets} onClose={()=>setPicking(false)} onPick={([c])=>{setPicking(false);void set([c.asset.id])}}/>}
 </div>
}
