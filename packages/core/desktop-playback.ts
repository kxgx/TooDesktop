import type { Command, DesktopPlacement, DesktopItem, DesktopMode, DesktopState, Settings, WallpaperDisplay } from '../contracts/index.ts'
import { desktopPlaylistSchema, settingsSchema } from '../contracts/index.ts'
import { AppError, type Store } from './store.ts'
import type { EventCoordinator } from '../events/coordinator.ts'
import { videoAssetIds } from '../events/video.ts'
import { randomUUID } from 'node:crypto'
import { characterOutfits, outfitForItem, syncCustomOutfits } from './character-catalog.ts'
import { desktopInteraction } from './desktop-interaction.ts'

type DesktopCommand = Extract<Command,{type:`desktop.${string}`}>
type WallpaperCommand = Extract<Command,{type:`wallpaper.${string}`}>
type OutfitApplyCommand = Extract<DesktopCommand,{type:'desktop.outfit.apply'}>
export type DesktopApplyContext = { mode: DesktopMode; state: DesktopState }
import { sameItem } from './desktop-item.ts'

// The only owner of mode switching and both playlists. Renderer navigation has no playback side effects.
export class DesktopPlayback {
  private value?: DesktopState
  busy = false
  private last = Date.now()
  private eventPending = false
  private interactionPending?:{elapsed:number}
  private closed = false
  private playbackRequested = false
  private ambientHeld=false
  holdAmbient(){const elapsed=Math.max(0,Date.now()-this.last);this.ambientHeld=true;let released=false;return()=>{if(released)return;released=true;this.ambientHeld=false;this.last=Date.now()-elapsed}}
  constructor(private store: Store, private events: EventCoordinator, private apply: (s:Settings, context:DesktopApplyContext)=>Promise<void>, private stopBackend:()=>Promise<void>, private settingsBackend:(s:Settings)=>Promise<void>, private displays:()=>WallpaperDisplay[], private changed:()=>void, private status:(text:string)=>void, private failed:(error:unknown)=>void) {}
  snapshot() {
    if (!this.value) {
      this.value = this.store.desktopState()
      // Never resume an interactive queue after restart. The saved daily wallpaper may be restored.
      for (const mode of ['wallpaper','tuling'] as const) {
        const p=this.value.profiles[mode]; p.autoPlay=false
        if(p.current?.kind==='event') p.current=p.settings.wallpaperId?{kind:'asset',id:p.settings.wallpaperId}:null
      }
      this.store.saveDesktopState(this.value)
      syncCustomOutfits(this.value.customOutfits)
    }
    return structuredClone(this.value)
  }
  private commit(state:DesktopState) { this.store.saveDesktopState(state); this.value=state; syncCustomOutfits(state.customOutfits); this.changed() }
  initializeCatalog() {
    // A final catalog migration can run while the initial renderer has already
    // requested a snapshot. Reload its one committed state before backend restore.
    if(this.store.finalCatalogInfo()){this.value=undefined;this.snapshot();this.changed();return}
    const s=this.snapshot()
    const ids=characterOutfits.flatMap(o=>[...o.eventIds]),revisions=ids.flatMap(id=>{const r=this.store.published().find(r=>r.spec.id===id);return r?[r]:[]})
    if(s.catalogVersion===1){
      // Newly bundled outfits supplement library membership, never replace saved queues or user assignments.
      const added=[...new Set(revisions.flatMap(r=>videoAssetIds(r.spec)))].filter(id=>!s.characterAssetIds.includes(id))
      if(added.length){s.characterAssetIds.push(...added);this.commit(s)}
      return
    }
    // Retain the initial shirt bootstrap while additional outfits may still be installing or were removed by the user.
    if(!characterOutfits.find(o=>o.id==='shirt-v1')!.eventIds.every(id=>revisions.some(r=>r.spec.id===id)))return
    const assets=[...new Set(revisions.flatMap(r=>videoAssetIds(r.spec)))]
    s.characterAssetIds=[...new Set([...s.characterAssetIds,...assets])];s.catalogVersion=1
    const initial=s.profiles.tuling.playlists.find(l=>l.name==='衬衣 · 日常')
    if(initial&&!initial.items.length&&assets[0])initial.items=[{kind:'asset',id:assets[0]}]
    this.commit(s)
  }
  // ---------- outfits that belong to a character (packages, removing a character) ----------
  /** A character's own outfits with their daily media. */
  characterOutfits(characterId:string){
    const s=this.snapshot()
    return s.customOutfits.filter(o=>o.characterId===characterId).map(o=>({id:o.id,name:o.name,assetId:o.assetId,dailies:s.outfitAssignments.filter(a=>a.outfitId===o.id&&a.item.kind==='asset').map(a=>a.item.id)}))
  }
  addCharacterOutfit(characterId:string,name:string,assetId:string,dailies:string[]){
    const s=this.snapshot(),id=`custom-${randomUUID()}`
    if(s.customOutfits.length>=200)throw new AppError('limit','自己添加的装扮最多 200 套')
    s.customOutfits=[...s.customOutfits,{id,name:name.slice(0,30),assetId,characterId}]
    for(const daily of dailies){const item={kind:'asset' as const,id:daily};s.outfitAssignments=[...s.outfitAssignments.filter(a=>!sameItem(a.item,item)),{item,outfitId:id}];if(!s.characterAssetIds.includes(daily))s.characterAssetIds.push(daily)}
    this.commit(s)
  }
  /** R027: a character's outfit gets a new picture (her default outfit follows her cover). */
  setCharacterOutfitArt(outfitId:string,assetId:string){
    const s=this.snapshot()
    if(!s.customOutfits.some(o=>o.id===outfitId))return
    s.customOutfits=s.customOutfits.map(o=>o.id===outfitId?{...o,assetId}:o)
    this.commit(s)
  }
  removeCharacterOutfits(characterId:string){
    const s=this.snapshot(),gone=new Set(s.customOutfits.filter(o=>o.characterId===characterId).map(o=>o.id))
    if(!gone.size)return
    s.customOutfits=s.customOutfits.filter(o=>!gone.has(o.id))
    s.outfitAssignments=s.outfitAssignments.map(a=>a.outfitId&&gone.has(a.outfitId)?{...a,outfitId:null}:a)
    s.favoriteOutfitIds=s.favoriteOutfitIds.filter(id=>!gone.has(id))
    if(gone.has(s.selectedOutfitId))s.selectedOutfitId='shirt-v1'
    this.commit(s)
  }
  private validateOutfit(id:string){if(!characterOutfits.some(o=>o.id===id))throw new AppError('outfit_missing','这套装扮不存在，请刷新后重试')}
  private validate(mode:DesktopMode,item:DesktopItem) {
    if(item.kind==='asset') { if(this.store.asset(item.id).kind==='audio')throw new AppError('invalid_media','壁纸需要图片或视频') }
    else { if(mode!=='tuling')throw new AppError('invalid_playlist','互动演出只能放在图零零桌面'); if(!this.store.published().some(r=>r.spec.id===item.id))throw new AppError('event_missing','这场演出尚未发布或已移除') }
  }
  private applyProfile(state:DesktopState,mode:DesktopMode){return this.apply(state.profiles[mode].settings,{mode,state})}
  async restore() { if(this.busy||this.closed||this.playbackRequested)return;await this.exclusive(async()=>{const s=this.snapshot(); if(s.activeMode){await this.applyProfile(s,s.activeMode);this.status(s.activeMode==='tuling'?'图零零桌面已启用':'普通壁纸已启用')}}) }
  private async exclusive(task:()=>Promise<void>) { if(this.busy||this.closed)throw new AppError('busy','桌面正在切换，请稍后重试');this.busy=true;try{await task()}finally{this.busy=false} }
  private async rollback(state:DesktopState,error:unknown) {
    this.status(error instanceof Error?error.message:String(error))
    for(const p of Object.values(state.profiles)){p.autoPlay=false;if(p.current?.kind==='event')p.current=p.settings.wallpaperId?{kind:'asset',id:p.settings.wallpaperId}:null}
    this.eventPending=false;this.commit(state)
    try { if(state.activeMode)await this.applyProfile(state,state.activeMode);else await this.stopBackend() }
    catch(restoreError){throw new AppError('restore_failed',`桌面切换失败；上一桌面恢复失败：${String(restoreError)}`)}
    throw error
  }
  async play(mode:DesktopMode,item?:DesktopItem,autoPlay?:boolean,revisionId?:string,wallpaperCommand?:Extract<WallpaperCommand,{type:'wallpaper.apply'}>,placement?:DesktopPlacement) {
    return this.exclusive(()=>this.playOnce(mode,item,autoPlay,revisionId,wallpaperCommand,placement))
  }
  private async playOnce(mode:DesktopMode,item?:DesktopItem,autoPlay?:boolean,revisionId?:string,wallpaperCommand?:Extract<WallpaperCommand,{type:'wallpaper.apply'}>,placement?:DesktopPlacement,outfitApply?:OutfitApplyCommand) {
      const before=this.snapshot(),next=structuredClone(before),p=next.profiles[mode],list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!
      if(outfitApply){
        this.validateOutfit(outfitApply.outfitId)
        // Resolve ownership from current main-owned data, including explicit overrides. Never accept a renderer queue.
        const published=this.store.published(),daily=this.store.assets().filter(a=>a.kind!=='audio'&&outfitForItem(next,{kind:'asset',id:a.id},published)===outfitApply.outfitId)
        if(!daily.length)throw new AppError('empty_outfit','这套装扮暂无日常壁纸，当前播放列表已保留')
        const available=this.displays(),target=outfitApply.target,display=target.scope==='single'?available.find(d=>d.id===target.displayId):available.find(d=>d.primary)||available[0]
        if(!display)throw new AppError('display_missing','目标显示器已断开，请重新选择屏幕')
        const replacement=desktopPlaylistSchema.parse({...list,name:`${characterOutfits.find(o=>o.id===outfitApply.outfitId)!.name} · 日常`,items:daily.map(a=>({kind:'asset',id:a.id})),order:'sequence',timing:'duration'})
        for(const chosen of replacement.items)this.validate(mode,chosen)
        p.playlists[p.playlists.indexOf(list)]=replacement
        item=replacement.items[0];autoPlay=true
        p.settings={...p.settings,wallpaperLayout:outfitApply.target.scope,wallpaperDisplayId:display.id,wallpaperAssignments:[],rotationIds:[],rotationMinutes:0}
      }
      const chosen=item || list.items[0] || p.current
      if(!chosen)throw new AppError('empty_playlist','播放列表为空，请先添加内容')
      this.validate(mode,chosen)
      if(placement){for(const a of placement.wallpaperAssignments){this.validate(mode,{kind:'asset',id:a.assetId});if(!this.displays().some(d=>d.id===a.displayId))throw new AppError('display_missing','显示器已变化，请刷新屏幕')}if(!this.displays().some(d=>d.id===placement.wallpaperDisplayId))throw new AppError('display_missing','目标显示器已断开');if(placement.wallpaperLayout==='per-display'&&!placement.wallpaperAssignments.length)throw new AppError('empty_placement','请至少为一个屏幕选择壁纸');p.settings={...p.settings,...placement}}
      const revision=chosen.kind==='event'?revisionId?this.store.revision(revisionId):this.store.published().find(r=>r.spec.id===chosen.id):undefined
      if(revision)this.store.validateEvent(revision.spec)
      this.playbackRequested=true
      await this.events.cancel();this.eventPending=false;this.interactionPending=undefined
      next.activeMode=mode
      if(before.activeMode&&before.activeMode!==mode)next.profiles[before.activeMode].autoPlay=false
      p.autoPlay=autoPlay ?? p.autoPlay; p.current=chosen
      try {
        if(chosen.kind==='asset') {
          const s=p.settings,available=this.displays(),savedDisplay=available.find(d=>d.id===s.wallpaperDisplayId)?.id||available.find(d=>d.primary)?.id||available[0].id,display=wallpaperCommand?.displayId||savedDisplay
          if(!this.displays().some(d=>d.id===display))throw new AppError('display_missing','目标显示器已断开')
          const layout=wallpaperCommand?.scope==='display'?'per-display':wallpaperCommand?.scope||s.wallpaperLayout
          const prior=wallpaperCommand?.scope==='display'&&s.wallpaperLayout!=='per-display'?available.flatMap(d=>s.wallpaperId&&(s.wallpaperLayout!=='single'||d.id===savedDisplay)?[{displayId:d.id,assetId:s.wallpaperId}]:[]):s.wallpaperAssignments
          p.settings={...s,paused:false,wallpaperId:chosen.id,wallpaperLayout:layout,wallpaperFit:wallpaperCommand?.fit||s.wallpaperFit,wallpaperDisplayId:display,wallpaperAssignments:placement?placement.wallpaperAssignments:layout==='per-display'?[...prior.filter(a=>a.displayId!==display),{displayId:display,assetId:chosen.id}]:s.wallpaperAssignments}
          if(mode==='tuling'&&!next.characterAssetIds.includes(chosen.id))next.characterAssetIds.push(chosen.id)
          this.status('正在应用桌面…');await this.applyProfile(next,mode)
        } else {
          // Ordinary wallpapers cannot remain under a character performance. Reuse only its own daily background.
          await this.applyProfile(next,mode)
          const media=videoAssetIds(revision!.spec).map(id=>this.store.asset(id))
          await this.events.trigger(revision!,media[0],false,media)
          this.eventPending=true
        }
        this.commit(next);this.last=Date.now();this.status(mode==='tuling'?'图零零桌面已启用':'普通壁纸已启用')
      }catch(error){await this.events.cancel();await this.rollback(before,error)}
  }
  private async applyOutfit(command:OutfitApplyCommand){
    return this.exclusive(()=>this.playOnce('tuling',undefined,true,undefined,undefined,undefined,command))
  }
  async stop() { await this.exclusive(async()=>{this.playbackRequested=true;await this.events.cancel();this.eventPending=false;this.interactionPending=undefined;await this.stopBackend();const s=this.snapshot();s.activeMode=null;for(const p of Object.values(s.profiles))p.autoPlay=false;this.commit(s);this.status('已恢复系统桌面')}) }
  interaction(){return desktopInteraction({desktop:this.snapshot(),assets:this.store.assets(),published:this.store.published(),event:this.events.state})}
  private settleInteraction(){
    if(!this.interactionPending||this.events.busy)return false
    const elapsed=this.interactionPending.elapsed;this.interactionPending=undefined;this.last=Date.now()-elapsed
    if(this.events.state.outcome!=='completed'||this.events.state.phase==='failed'){
      const s=this.snapshot();s.profiles.tuling.autoPlay=false;this.commit(s)
    }else this.changed()
    return true
  }
  settleEvents(){this.settleInteraction()}
  /** The orb's 待机 tab: switch the desktop to one of the applied outfit's own daily videos. */
  private async playIdle(outfitId:string,assetId:string){
    const s=this.snapshot(),pool=this.interaction()
    if(this.events.busy)throw new AppError('busy','当前演出尚未结束，请稍后再切换待机动画')
    if(pool.outfitId!==outfitId||s.activeMode!=='tuling')throw new AppError('outfit_changed','当前桌面装扮已变化，请重新打开菜单')
    if(!pool.dailies.some(d=>d.assetId===assetId))throw new AppError('asset_missing','这段待机动画不属于当前桌面装扮')
    return this.play('tuling',{kind:'asset',id:assetId})
  }
  private async triggerInteraction(outfitId:string,eventId:string){
    return this.exclusive(async()=>{
      this.settleInteraction()
      const s=this.snapshot(),pool=this.interaction()
      if(this.events.busy)throw new AppError('busy','当前演出尚未结束，请稍后再选择互动')
      if(pool.outfitId!==outfitId||s.activeMode!=='tuling'||s.profiles.tuling.current?.kind!=='asset')throw new AppError('outfit_changed','当前桌面装扮已变化，请重新打开互动菜单')
      if(!pool.items.some(i=>i.eventId===eventId))throw new AppError('event_missing','这场互动不属于当前桌面装扮，或已被移除')
      const revision=this.store.published().find(r=>r.spec.id===eventId)!
      this.store.validateEvent(revision.spec)
      const media=videoAssetIds(revision.spec).map(id=>this.store.asset(id))
      this.interactionPending={elapsed:Math.max(0,Date.now()-this.last)}
      try {await this.events.trigger(revision,media[0],false,media);this.changed()}
      catch(error){this.settleInteraction();throw error}
    })
  }
  async settings(mode:DesktopMode,patch:Extract<Command,{type:'desktop.settings'}>['patch']) {
    await this.exclusive(async()=>{
      this.settleInteraction()
      const before=this.snapshot(),next=structuredClone(before),p=next.profiles[mode],s=settingsSchema.parse({...p.settings,...patch})
      for(const id of [...s.rotationIds,...s.wallpaperAssignments.map(a=>a.assetId)])this.validate(mode,{kind:'asset',id})
      if(s.wallpaperLayout==='per-display'&&s.wallpaperId&&!s.wallpaperAssignments.length)s.wallpaperAssignments=[{displayId:s.wallpaperDisplayId||this.displays().find(d=>d.primary)!.id,assetId:s.wallpaperId}]
      p.settings=s
      if(patch.rotationIds!==undefined||patch.rotationMinutes!==undefined){const list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!;list.items=s.rotationIds.map(id=>({kind:'asset',id}));list.intervalSeconds=Math.max(5,s.rotationMinutes*60||300);list.timing='interval';p.autoPlay=s.rotationMinutes>0}
      if(s.paused)p.autoPlay=false
      try {
        if(next.activeMode===mode){if(this.events.busy)throw new AppError('busy','请结束演出后调整桌面设置');const old=before.profiles[mode].settings
          if(old.wallpaperLayout!==s.wallpaperLayout||old.wallpaperFit!==s.wallpaperFit||old.wallpaperDisplayId!==s.wallpaperDisplayId||JSON.stringify(old.wallpaperAssignments)!==JSON.stringify(s.wallpaperAssignments))await this.applyProfile(next,mode)
          else await this.settingsBackend(s)
        }
        this.commit(next);this.last=Date.now()
      }catch(error){if(next.activeMode===mode&&!this.events.busy)await this.rollback(before,error);throw error}
    })
  }
  async next(mode:DesktopMode,direction:'next'|'previous'='next') {
    const s=this.snapshot(),p=s.profiles[mode],list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!,items=list.items
    if(!items.length)throw new AppError('empty_playlist','播放列表为空，请先添加内容')
    const index=items.findIndex(i=>sameItem(i,p.current)),delta=direction==='previous'?-1:1
    const target=index<0?(direction==='previous'?items.length-1:0):list.order==='shuffle'&&items.length>1?(index+1+Math.floor(Math.random()*(items.length-1)))%items.length:(index+delta+items.length)%items.length
    await this.play(mode,items[target],p.autoPlay)
  }
  async command(c:DesktopCommand) {
    if(c.type==='desktop.interaction.status')return this.interaction()
    if(c.type==='desktop.interaction.trigger')return this.triggerInteraction(c.outfitId,c.eventId)
    if(c.type==='desktop.interaction.idle')return this.playIdle(c.outfitId,c.assetId)
    if(c.type==='desktop.outfit.apply')return this.applyOutfit(c)
    if(c.type==='desktop.configure')return this.play(c.mode,{kind:'asset',id:c.assetId},false,undefined,undefined,c.placement)
    if(c.type==='desktop.play')return this.play(c.mode,c.item,c.autoPlay)
    if(c.type==='desktop.stop')return this.stop()
    if(c.type==='desktop.next')return this.next(c.mode,c.direction)
    if(c.type==='desktop.settings')return this.settings(c.mode,c.patch)
    if(c.type==='desktop.layout')throw new AppError('invalid_request','布局查询由原生服务处理')
    if(this.busy||this.closed)throw new AppError('busy','桌面正在切换，请稍后重试')
    const s=this.snapshot()
    if(c.type==='desktop.interaction.widget'){
      if(c.patch.position&&!this.displays().some(d=>d.id===c.patch.position!.displayId))throw new AppError('display_missing','悬浮球所在屏幕已断开')
      s.interactionWidget={...s.interactionWidget,...c.patch};this.commit(s);return
    }
    if(c.type==='desktop.outfit.favorite'){this.validateOutfit(c.outfitId);s.favoriteOutfitIds=s.favoriteOutfitIds.filter(id=>id!==c.outfitId);if(c.favorite)s.favoriteOutfitIds.push(c.outfitId);this.commit(s);return}
    if(c.type==='desktop.outfit.custom.save'){
      if(this.store.asset(c.assetId).kind!=='image')throw new AppError('invalid_media','装扮需要一张图片')
      const id=c.outfitId||`custom-${randomUUID()}`
      if(c.outfitId&&!s.customOutfits.some(o=>o.id===c.outfitId))throw new AppError('outfit_missing','这套装扮已删除')
      if(!c.outfitId&&s.customOutfits.length>=200)throw new AppError('limit','自己添加的装扮最多 200 套')
      s.customOutfits=c.outfitId?s.customOutfits.map(o=>o.id===id?{...o,name:c.name,assetId:c.assetId}:o):[...s.customOutfits,{id,name:c.name,assetId:c.assetId,characterId:c.characterId||'tuling'}]
      if(!c.outfitId)s.selectedOutfitId=id
      this.commit(s);return
    }
    if(c.type==='desktop.outfit.custom.remove'){
      if(!s.customOutfits.some(o=>o.id===c.outfitId))return
      if(desktopInteraction({desktop:s,assets:this.store.assets(),published:this.store.published(),event:this.events.state}).outfitId===c.outfitId&&s.activeMode==='tuling')throw new AppError('busy','这套装扮正在桌面上播放，先换一套再删除')
      s.customOutfits=s.customOutfits.filter(o=>o.id!==c.outfitId)
      // Its content stays in the library, just no longer belongs to an outfit.
      s.outfitAssignments=s.outfitAssignments.map(a=>a.outfitId===c.outfitId?{...a,outfitId:null}:a)
      s.favoriteOutfitIds=s.favoriteOutfitIds.filter(id=>id!==c.outfitId)
      if(s.selectedOutfitId===c.outfitId)s.selectedOutfitId='shirt-v1'
      this.commit(s);return
    }
    if(c.type==='desktop.outfit.select'){this.validateOutfit(c.outfitId);s.selectedOutfitId=c.outfitId;this.commit(s);return}
    if(c.type==='desktop.outfit.assign'){this.validate('tuling',c.item);if(c.outfitId)this.validateOutfit(c.outfitId);s.outfitAssignments=[...s.outfitAssignments.filter(a=>!sameItem(a.item,c.item)),{item:c.item,outfitId:c.outfitId}];if(c.item.kind==='asset'&&!s.characterAssetIds.includes(c.item.id))s.characterAssetIds.push(c.item.id);this.commit(s);return}
    if(c.type==='desktop.library.add') { const outfitId=c.outfitId||s.selectedOutfitId;this.validateOutfit(outfitId);for(const id of c.assetIds)this.validate('tuling',{kind:'asset',id});s.characterAssetIds=[...new Set([...s.characterAssetIds,...c.assetIds])];for(const id of c.assetIds){const item={kind:'asset' as const,id};s.outfitAssignments=[...s.outfitAssignments.filter(a=>!sameItem(a.item,item)),{item,outfitId}]}this.commit(s);return }
    const p=s.profiles[c.mode]
    if(c.type==='desktop.playlist.save'){
      for(const item of c.playlist.items)this.validate(c.mode,item)
      const i=p.playlists.findIndex(l=>l.id===c.playlist.id);if(i<0){p.playlists.push(c.playlist);p.selectedPlaylistId=c.playlist.id;p.autoPlay=false}else p.playlists[i]=c.playlist
      if(!c.playlist.items.length&&p.selectedPlaylistId===c.playlist.id)p.autoPlay=false
    } else if(c.type==='desktop.playlist.select') { if(!p.playlists.some(l=>l.id===c.id))throw new AppError('playlist_missing','播放列表不存在');p.selectedPlaylistId=c.id;p.autoPlay=false }
    else if(c.type==='desktop.playlist.delete'){if(p.playlists.length===1)throw new AppError('playlist_required','至少保留一个播放列表');p.playlists=p.playlists.filter(l=>l.id!==c.id);if(p.selectedPlaylistId===c.id){p.selectedPlaylistId=p.playlists[0].id;p.autoPlay=false}}
    else if(c.type==='desktop.autoplay') { if(c.enabled){return this.play(c.mode,p.current&&p.playlists.find(l=>l.id===p.selectedPlaylistId)!.items.some(i=>sameItem(i,p.current))?p.current:undefined,true)}p.autoPlay=false }
    this.commit(s);this.last=Date.now()
  }
  async tick() {
    try{await this.tickOnce()}catch(error){const s=this.snapshot();if(s.activeMode)s.profiles[s.activeMode].autoPlay=false;this.commit(s);this.failed(error)}
  }
  private async tickOnce() {
    if(this.ambientHeld)return
    if(this.busy||this.closed)return
    const s=this.snapshot(),mode=s.activeMode;if(!mode)return
    const p=s.profiles[mode]
    if(this.events.busy){this.last=Date.now();return}
    if(this.settleInteraction())return
    if(this.eventPending){this.eventPending=false;this.last=Date.now();if(this.events.state.outcome!=='completed'||this.events.state.phase==='failed'){p.autoPlay=false;this.commit(s);return}if(p.autoPlay){await this.advance(mode);return}}
    if(!p.autoPlay||p.settings.paused||p.current?.kind==='event')return
    const list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!
    if(!list.items.length)return
    const asset=p.current?.kind==='asset'?this.store.asset(p.current.id):undefined
    const duration=list.timing==='duration'&&asset?.durationMs?Math.max(1000,asset.durationMs):list.intervalSeconds*1000
    if(Date.now()-this.last>=duration)await this.advance(mode)
  }
  private async advance(mode:DesktopMode){try{await this.next(mode)}catch(error){const s=this.snapshot();s.profiles[mode].autoPlay=false;this.commit(s);this.failed(error)}}
  async close(){this.closed=true;while(this.busy)await new Promise(r=>setTimeout(r,50))}
}
