import { useState } from 'react'
import type { Command, DesktopItem, Snapshot } from '../../../../packages/contracts/index.ts'
import { characterOutfits, visibleCharacterOutfits, outfitForItem } from '../../../../packages/core/character-catalog.ts'
import { Modal } from './ui/dialog.tsx'
import { Select } from './ui/select.tsx'

export function OutfitManager({snapshot,request,onClose}:{snapshot:Snapshot;request(c:Command,message?:string):Promise<unknown>;onClose():void}){
 const [tab,setTab]=useState<'asset'|'event'>('asset'),[query,setQuery]=useState(''),[busy,setBusy]=useState(false),[error,setError]=useState('')
 const revisions=snapshot.published.filter((r,i,all)=>all.findIndex(v=>v.spec.id===r.spec.id)===i)
 const used=new Set(revisions.flatMap(r=>r.spec.videoClips?.map(c=>c.assetId)||[r.spec.assetId]))
 const displayName=(id:string,fallback:string)=>{for(const outfit of characterOutfits){const index=outfit.eventIds.findIndex(eventId=>revisions.some(r=>r.spec.id===eventId&&r.spec.assetId===id));if(index>=0&&outfit.dailyNames[index])return `${outfit.name} · ${outfit.dailyNames[index]}`}return fallback}
 const rows=tab==='asset'?snapshot.assets.filter(a=>a.kind!=='audio'&&(snapshot.desktop.characterAssetIds.includes(a.id)||used.has(a.id))).map(a=>({item:{kind:'asset',id:a.id} as DesktopItem,name:a.name,thumbnail:a.thumbnail})):revisions.map(r=>({item:{kind:'event',id:r.spec.id} as DesktopItem,name:r.spec.name,thumbnail:snapshot.assets.find(a=>a.id===r.spec.assetId)?.thumbnail}))
 async function assign(item:DesktopItem,outfitId:string){setBusy(true);setError('');try{await request({type:'desktop.outfit.assign',item,outfitId:outfitId||null})}catch(e){setError(e instanceof Error?e.message:String(e))}finally{setBusy(false)}}
 return <Modal title="装扮内容管理" className="outfit-manager-dialog" onClose={onClose}><div className="outfit-manager-body">
  <p>把日常壁纸和已发布演出归入对应装扮。调整归属不会更改正在播放的桌面或播放列表。</p>
  <div className="outfit-manager-toolbar"><div className="tabs">{(['asset','event'] as const).map(t=><button key={t} className={tab===t?'selected':''} onClick={()=>setTab(t)}>{t==='asset'?'日常壁纸':'互动演出'}</button>)}</div><input aria-label="搜索可分配内容" placeholder="搜索名称" value={query} onChange={e=>setQuery(e.target.value)}/></div>
  <div className="outfit-manager-rows">{rows.map(r=>({...r,label:r.item.kind==='asset'?displayName(r.item.id,r.name):r.name,outfitId:outfitForItem(snapshot.desktop,r.item,snapshot.published)})).filter(r=>(r.name+r.label).toLowerCase().includes(query.toLowerCase())).map(row=><div className="outfit-manager-row" key={row.item.id}>{row.thumbnail&&<img src={row.thumbnail} alt=""/>}<span title={row.name}>{row.label}</span><Select aria-label={`${row.label}所属装扮`} value={row.outfitId||''} disabled={busy} onChange={e=>void assign(row.item,e.target.value)}><option value="">未分配</option>{row.outfitId&&!visibleCharacterOutfits.some(o=>o.id===row.outfitId)&&<option value={row.outfitId} disabled>原装扮（已隐藏）</option>}{visibleCharacterOutfits.map(o=><option key={o.id} value={o.id}>{o.name}</option>)}</Select></div>)}{!rows.length&&<p className="empty-state">暂无内容。可在衣橱“本套内容”中添加视频，或在演出工作室发布作品。</p>}</div>
  {error&&<div className="display-inline-error"><span>{error}</span><button onClick={()=>void request({type:'app.copy-diagnostics'},'诊断已复制')}>复制诊断</button></div>}
  <footer><span/><button onClick={onClose}>完成</button></footer>
 </div></Modal>
}
