import type { DesktopInteractionState, Snapshot } from '../contracts/index.ts'
import { characterOutfits, outfitForItem } from './character-catalog.ts'
import { videoAssetIds } from '../events/video.ts'

// The active wallpaper owns the interaction pool. Browsing the wardrobe never changes it.
export function desktopInteraction(snapshot:Pick<Snapshot,'desktop'|'published'|'assets'|'event'|'music'|'rps'>):DesktopInteractionState {
  const { desktop, published, assets, event }=snapshot
  const current=desktop.profiles.tuling.current
  const outfitId=desktop.activeMode==='tuling'&&current?outfitForItem(desktop,current,published):null
  const outfit=characterOutfits.find(o=>o.id===outfitId)
  const items=outfit?published.filter((r,i)=>published.findIndex(v=>v.spec.id===r.spec.id)===i&&outfitForItem(desktop,{kind:'event',id:r.spec.id},published)===outfit.id).map(r=>({eventId:r.spec.id,name:r.spec.name,durationMs:r.spec.durationMs,thumbnail:assets.find(a=>a.id===videoAssetIds(r.spec)[0])?.thumbnail||'',available:videoAssetIds(r.spec).every(id=>assets.some(a=>a.id===id))})):[]
  // Every daily of the applied outfit (videos and pictures), the same list as 本套内容 → 日常壁纸.
  const dailies=outfit?assets.filter(a=>a.kind!=='audio'&&outfitForItem(desktop,{kind:'asset',id:a.id},published)===outfit.id).map(a=>({assetId:a.id,name:a.name,durationMs:a.durationMs||0,thumbnail:a.thumbnail,current:current?.kind==='asset'&&current.id===a.id})):[]
  return {outfitId:outfit?.id||null,outfitName:outfit?.name||'',items,dailies,phase:event.phase,eventName:event.name||'',widget:desktop.interactionWidget,...(snapshot.music?{music:snapshot.music}:{}),...(snapshot.rps?{rps:snapshot.rps}:{})}
}

export const interactionRequestTypes:ReadonlySet<string>=new Set(['rps.status','rps.start','music.status','music.start','music.stop','music.dismiss','desktop.interaction.status','desktop.interaction.trigger','desktop.interaction.idle','desktop.interaction.widget','event.cancel','app.copy-diagnostics'])
