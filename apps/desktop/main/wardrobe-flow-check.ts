import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { WallpaperBackend, WallpaperPlan } from '../../../packages/integrations/lively.ts'
import { outfitContent } from '../../../packages/core/character-catalog.ts'
import { checkSelectGeometry } from './select-check.ts'

const delay=(ms:number)=>new Promise(r=>setTimeout(r,ms))
/** Real renderer → preload → Application → scheduler, with a test-only backend that cannot change the user's desktop. */
export async function runWardrobeFlowCheck(main:BrowserWindow,core:Application,directory:string,backend:WallpaperBackend){
 main.show();main.focus();main.webContents.focus()
 const js=(code:string)=>main.webContents.executeJavaScript(code)
 const click=async(selector:string)=>{main.focus();main.webContents.focus();await js(`document.querySelector(${JSON.stringify(selector)}).click()`);await delay(200)}
 const select=async(selector:string,value:string)=>{await js(`(()=>{const s=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(s,${JSON.stringify(value)});s.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(150)}
 const capture=async(name:string)=>{await js('document.fonts.ready.then(()=>true)');await delay(200);writeFileSync(join(directory,name+'.png'),(await main.webContents.capturePage()).toPNG())}
 const plans:WallpaperPlan[]=[],original={apply:backend.apply,settings:backend.settings,stop:backend.stop}
 let failNext=false
 backend.apply=async(plan)=>{if(failNext){failNext=false;throw new Error('测试壁纸引擎失败')}plans.push(structuredClone(plan))}
 backend.settings=async()=>{};backend.stop=async()=>{}
 try{
  await click('[title="图零零桌面"]');await delay(1400)
  const initial=core.snapshot().desktop,checks=[]
  for(const [width,height] of [[1320,900],[1060,720],[1600,1000]]){
   main.setSize(width,height);await delay(180)
   for(const theme of ['light','dark']){
    await select('[aria-label="界面主题"]',theme)
    assert.equal(await js('document.documentElement.dataset.theme'),theme,'The actual renderer theme must match the capture label')
    assert.equal(await js("getComputedStyle(document.querySelector('.wardrobe-rail')).backgroundColor"),theme==='dark'?'rgb(36, 36, 39)':'rgb(255, 255, 255)')
    assert(await js(`(()=>{const r=document.querySelector('.wardrobe-desktop-action').getBoundingClientRect(),p=document.querySelector('.desktop-player').getBoundingClientRect(),g=document.querySelector('.wardrobe-grid').getBoundingClientRect(),rail=document.querySelector('.wardrobe-rail').getBoundingClientRect(),shortcuts=document.querySelector('.wardrobe-shortcuts').getBoundingClientRect(),tiles=[...document.querySelectorAll('.wardrobe-tile')].map(e=>e.getBoundingClientRect());return r.bottom<=p.top&&r.left>=0&&r.right<rail.left&&shortcuts.bottom<=p.top+1&&g.bottom<=shortcuts.top&&tiles.length===9&&new Set(tiles.map(t=>Math.round(t.x))).size===3&&new Set(tiles.map(t=>Math.round(t.y))).size===3&&tiles.every(t=>t.top>=g.top&&t.bottom<=g.bottom+1)&&document.documentElement.scrollWidth===innerWidth})()`),'Nine outfits, secondary entries and the compact stage controls fit without overflow')
    assert.equal(await js("document.querySelector('.wardrobe-set-desktop').disabled"),false)
    await capture(`wardrobe-flow-${width}-${theme}`)
    await checkSelectGeometry(main,directory,`wardrobe-flow-${width}-${theme}`,'select[aria-label="装扮展示屏幕"]')
    await select('[aria-label="装扮展示屏幕"]','all')
    assert.deepEqual(core.snapshot().desktop,initial,'Choosing a target is a local draft')
    await select('[aria-label="装扮展示屏幕"]',core.snapshot().displays[0].id)
    checks.push({width,height,theme,nineGridFits:true,openScreenPicker:true})
   }
  }
  // The final catalog now supplies all 13 visible outfits. Make one genuinely empty
  // through explicit assignments in this disposable store, rather than assume old media gaps.
  for(const asset of outfitContent(core.snapshot(),'forest-v1').assets)await core.request({type:'desktop.outfit.assign',item:{kind:'asset',id:asset.id},outfitId:null})
  await click('[aria-label="森野漫游装扮"]')
  assert.equal(await js("document.querySelector('.wardrobe-set-desktop').disabled"),true)
  assert(await js("document.querySelector('.wardrobe-desktop-action').innerText.includes('暂无日常')"))
  const empty=core.snapshot().desktop
  await click('.wardrobe-set-desktop');assert.deepEqual(core.snapshot().desktop,empty);assert.equal(plans.length,0)
  await capture('wardrobe-flow-empty')
  await click('[aria-label="衬衣装扮"]')
  const daily=outfitContent(core.snapshot(),'shirt-v1').assets.map(a=>({kind:'asset' as const,id:a.id})),profile=core.snapshot().desktop.profiles.tuling
  assert.equal(daily.length,3)
  // Seed a mixed old queue in disposable data to verify that explicit application really replaces it.
  const eventId=core.snapshot().published[0].spec.id
  await core.request({type:'desktop.playlist.save',mode:'tuling',playlist:{...profile.playlists[0],items:[{kind:'event',id:eventId},daily[1]]}})
  await delay(160)
  await click('.wardrobe-set-desktop')
  for(let i=0;i<30&&core.snapshot().desktop.activeMode!=='tuling';i++)await delay(100)
  const applied=core.snapshot().desktop,p=applied.profiles.tuling,list=p.playlists.find(l=>l.id===p.selectedPlaylistId)!
  assert.equal(plans.length,1);assert.deepEqual(list.items,daily);assert.deepEqual(p.current,daily[0]);assert.equal(p.autoPlay,true)
  assert.equal(plans[0].targets[0].monitor,core.snapshot().displays[0].index);assert.equal(core.snapshot().event.phase,'idle')
  assert.deepEqual(applied.profiles.wallpaper,initial.profiles.wallpaper)
  await click('[aria-label="打开播放列表"]')
  assert.equal(await js("document.querySelectorAll('.queue-row').length"),3)
  assert(await js("!document.querySelector('.queue-items').innerText.includes('互动演出')"))
  await capture('wardrobe-flow-applied-queue');await click('[aria-label="关闭播放列表"]')
  if(core.snapshot().displays.length>1){
   const secondary=core.snapshot().displays[1]
   await select('[aria-label="装扮展示屏幕"]',secondary.id);await click('.wardrobe-set-desktop')
   assert.equal(plans.at(-1)?.targets[0].monitor,secondary.index)
   assert.equal(core.snapshot().desktop.profiles.tuling.settings.wallpaperDisplayId,secondary.id)
  }
  await select('[aria-label="装扮展示屏幕"]','all');await click('.wardrobe-set-desktop')
  assert.equal(plans.at(-1)?.layout,'duplicate');assert.equal(core.snapshot().desktop.profiles.tuling.settings.wallpaperLayout,'duplicate')
  await click('[aria-label="晴日学园装扮"]')
  assert.equal(core.desktop.interaction().outfitId,'shirt-v1','Browsing academy retains the applied shirt interaction pool')
  const beforeModes=core.snapshot().desktop
  await click('[aria-label="下一页装扮"]')
  for(const mode of ['听首歌','玩个小游戏']){
   await click(`[aria-label="${mode}"]`)
   assert.equal(await js("document.querySelector('.wardrobe-applied-outfit strong').textContent"),'衬衣','Mode panels use the applied outfit, not the browsed academy')
   assert(await js("!document.querySelector('.wardrobe-desktop-action').closest('.wardrobe-rail')&&document.querySelectorAll('.wardrobe-portal').length===2"))
   await click('[aria-label="返回衣橱"]')
   assert(await js("document.querySelector('.wardrobe-pagination').textContent.includes('10–13')"),'Returning retains the closet page')
  }
  assert.deepEqual(core.snapshot().desktop,beforeModes,'Opening mode panels never starts a session or changes queues')
  await click('[aria-label="上一页装扮"]')
  const academyDaily=outfitContent(core.snapshot(),'academy-v1').assets.map(a=>({kind:'asset' as const,id:a.id}))
  assert.equal(academyDaily.length,3)
  await click('.wardrobe-set-desktop')
  const academyProfile=core.snapshot().desktop.profiles.tuling
  assert.deepEqual(academyProfile.playlists.find(l=>l.id===academyProfile.selectedPlaylistId)!.items,academyDaily,'Academy replaces the shirt queue with only its own daily videos')
  assert.equal(core.desktop.interaction().outfitId,'academy-v1');assert.equal(core.desktop.interaction().items.length,3)
  await click('[aria-label="打开互动菜单"]')
  assert.equal(await js('document.querySelectorAll(".desktop-interaction-popover .interaction-item").length'),3)
  assert(await js('document.querySelector(".desktop-interaction-popover").innerText.includes("晴日学园")'))
  await capture('wardrobe-flow-academy-interaction');await click('[aria-label="关闭互动菜单"]')
  await select('[aria-label="装扮展示屏幕"]',core.snapshot().displays[0].id)
  const beforeFailure=core.snapshot().desktop;failNext=true
  await click('.wardrobe-set-desktop')
  const failed=core.snapshot().desktop
  assert.deepEqual(failed.profiles.tuling.playlists,beforeFailure.profiles.tuling.playlists)
  assert.deepEqual(failed.profiles.tuling.settings,beforeFailure.profiles.tuling.settings)
  assert.equal(failed.profiles.tuling.autoPlay,false)
  assert(await js("document.body.innerText.includes('测试壁纸引擎失败')&&document.body.innerText.includes('复制诊断')"),'Backend errors use shared diagnostic UI')
  await capture('wardrobe-flow-failed')
  writeFileSync(join(directory,'wardrobe-flow-result.json'),JSON.stringify({checks,actualRendererIPC:true,backend:'test-only; no OS wallpaper changed',allDailyReplacement:true,eventsExcluded:true,firstItemAndAutoplay:true,emptyOutfitPreservesQueue:true,screenDraftIsolated:true,singleAndDuplicateTargets:true,academyQueueReplacement:true,academyInteractionPool:true,failureRollback:true,sharedDiagnostics:true,nativeActionsTested:false},null,2))
 }finally{await core.desktop.stop();Object.assign(backend,original)}
}
