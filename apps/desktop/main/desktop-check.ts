import assert from 'node:assert/strict'
import { readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import { characterOutfits, visibleCharacterOutfits } from '../../../packages/core/character-catalog.ts'
import type { WallpaperBackend } from '../../../packages/integrations/lively.ts'
import { runWardrobeFlowCheck } from './wardrobe-flow-check.ts'
const delay=(ms:number)=>new Promise(r=>setTimeout(r,ms))
// Disposable app data; tests metadata and renderer only. Never starts Lively or native performances.
export async function runDesktopCheck(main:BrowserWindow,core:Application,directory:string,backend:WallpaperBackend){
 if(process.env.TOO_WARDROBE_CHECK_SCOPE==='flow')return runWardrobeFlowCheck(main,core,directory,backend)
 const js=(code:string)=>main.webContents.executeJavaScript(code)
 const click=async(selector:string)=>{main.focus();main.webContents.focus();await js(`document.querySelector(${JSON.stringify(selector)}).dispatchEvent(new MouseEvent('click',{bubbles:true}))`);await delay(180)}
 const theme=async(value:string)=>{await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(180)}
 const capture=async(name:string)=>{await js('document.fonts.ready.then(()=>true)');await delay(200);writeFileSync(join(directory,name+'.png'),(await main.webContents.capturePage()).toPNG())}
 const geometry=()=>js(`(()=>{const rect=s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.x,r.y,r.width,r.height]};return {bar:rect('.appbar'),sidebar:rect('.studio-sidebar'),player:rect('.desktop-player')}})()`)
 const lobbyGeometry=()=>js(`['.character-stage','.wardrobe-rail','.character-content-peek'].map(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`)
 const contentGeometry=()=>js(`['.character-content','.character-selection','.character-apply'].map(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.x,r.y,r.width,r.height]})`)
 const settled=async(id:string)=>{for(let n=0;n<100;n++){if(await js(`(()=>{const s=document.querySelector('.character-stage');return s?.dataset.outfit===${JSON.stringify(id)}&&s.dataset.turning==='false'&&s.dataset.state==='ready'&&Number(s.dataset.frames)>0})()`))return;await delay(50)}const state=await js(`({stage:{...document.querySelector('.character-stage')?.dataset},focus:document.hasFocus(),hidden:document.hidden,dialog:!!document.querySelector('dialog[open],[aria-modal="true"]')})`);writeFileSync(join(directory,'stage-failure.json'),JSON.stringify(state,null,2));await capture('stage-failure');assert.fail('Wardrobe did not settle at '+id+' '+JSON.stringify(state))}
 const verifyGraphics=async()=>{
 const playbackBefore=core.snapshot().desktop.profiles
 await settled('shirt-v1')
 // Allow the emulated preference-change event to finish its one requested paint.
 await delay(200)
 const idleFrames=await js('document.querySelector(".character-stage").dataset.frames')
 await delay(400)
 const idleAfter=Number(await js('document.querySelector(".character-stage").dataset.frames'))
 assert(idleAfter>Number(idleFrames)&&idleAfter-Number(idleFrames)<=16,'Visible idle animation is capped at 30 fps')
 await click('[aria-label="播放选项"]');await delay(120)
 const pausedFrames=await js('document.querySelector(".character-stage").dataset.frames')
 await delay(300);assert.equal(await js('document.querySelector(".character-stage").dataset.frames'),pausedFrames,'Modal pauses idle rendering')
 await js("document.querySelector('dialog').dispatchEvent(new Event('cancel',{cancelable:true}))");await delay(200)
 // Test the real WebGL context-loss recovery without touching desktop playback or input.
 await js(`(()=>{const c=document.querySelector('.character-stage canvas');window.__wardrobeLost=c.getContext('webgl2').getExtension('WEBGL_lose_context');window.__wardrobeLost.loseContext()})()`)
 await delay(250)
 assert.equal(await js('document.querySelector(".character-stage").dataset.state'),'error')
 assert(await js(`(()=>{const i=document.querySelector('.character-stage-fallback');return i.complete&&i.naturalWidth>0&&document.querySelector('.character-stage-notice').innerText.includes('复制诊断')})()`),'Context loss retains static art and shared diagnostics')
 await capture('solid-context-fallback')
 await js('window.__wardrobeLost.restoreContext()')
 await settled('shirt-v1')
 await js(`document.querySelector('.character-stage canvas').getContext('webgl2').getExtension('WEBGL_lose_context').loseContext()`)
 await delay(250);await click('.character-stage-notice button:first-child');await settled('shirt-v1')
 await capture('solid-context-recovered')
 assert.deepEqual(core.snapshot().desktop.profiles,playbackBefore,'Graphics recovery never invokes playback')
 }
 main.setSize(1320,900);main.show();main.focus();main.webContents.focus()
 if(process.env.TOO_WARDROBE_CHECK_SCOPE==='art'){
  await click('[title="图零零桌面"]')
  const beforeProfiles=core.snapshot().desktop.profiles, beforeFavorites=core.snapshot().desktop.favoriteOutfitIds
  const updated=['academy-v1','badminton-v1','fairy-v1','chef-v1','equestrian-v1']
  const checks=[]
  let page=1
  for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
   main.setSize(width,height);await delay(180)
   for(const mode of ['light','dark']){
    await theme(mode)
    for(const id of updated){
     const index=visibleCharacterOutfits.findIndex(o=>o.id===id),targetPage=Math.floor(index/9)+1
     if(page!==targetPage){await click(page<targetPage?'[aria-label="下一页装扮"]':'[aria-label="上一页装扮"]');page=targetPage}
     const outfit=visibleCharacterOutfits[index]
     await click('[aria-label="'+outfit.name+'装扮"]');await settled(id)
     const poseFile=readdirSync(join(process.cwd(),'out/renderer/assets')).find(file=>file.startsWith(outfit.portrait.replace('.png','-'))&&file.endsWith('.png'))
     assert(poseFile,'Replacement pose is included in the build')
     const poseUrl=new URL('./assets/'+poseFile,main.webContents.getURL()).href
     const art=await js(`(async()=>{
      const cover=document.querySelector('[aria-label="'+${JSON.stringify(outfit.name)}+'装扮"] img');await cover.decode();
      const pose=new Image();pose.src=${JSON.stringify(poseUrl)};await pose.decode();
      const alpha=image=>{const c=document.createElement('canvas');c.width=image.naturalWidth;c.height=image.naturalHeight;const x=c.getContext('2d');x.drawImage(image,0,0);const p=x.getImageData(0,0,c.width,c.height).data;let transparent=0;for(let i=3;i<p.length;i+=4)if(p[i]===0)transparent++;return {width:c.width,height:c.height,transparentFraction:transparent/(c.width*c.height),corners:[p[3],p[c.width*4-1],p[(c.height-1)*c.width*4+3],p[p.length-1]]}};
      return {cover:alpha(cover),pose:alpha(pose),frames:Number(document.querySelector('.character-stage').dataset.frames)}
     })()`)
     for(const image of [art.cover,art.pose]){assert.equal(image.width,937);assert(image.height>=1678);assert(image.transparentFraction>.35);assert.deepEqual(image.corners,[0,0,0,0])}
     assert.equal(await js('document.querySelector(".character-stage").dataset.playbackRate'),'0.5')
     assert(await js(`document.documentElement.scrollWidth===window.innerWidth`))
     assert.deepEqual(core.snapshot().desktop.profiles,beforeProfiles,'Art browsing never changes desktop playback')
     assert.deepEqual(core.snapshot().desktop.favoriteOutfitIds,beforeFavorites)
     await capture(`user-art-${id}-${width}-${mode}`)
     checks.push({width,height,theme:mode,outfit:id,...art})
    }
   }
  }
  main.setSize(1320,900);await theme('light')
  await click('[aria-label="上一页装扮"]');await click('[aria-label="晨露精灵装扮"]');await settled('fairy-v1')
  await click('[aria-label="重播换装动画"]')
  for(let frame=0;frame<6;frame++){await delay(150);await capture('user-art-turn-'+frame)}
  await settled('fairy-v1')
  assert.deepEqual(core.snapshot().desktop.profiles,beforeProfiles)
  assert.equal(core.snapshot().event.phase,'idle')
  writeFileSync(join(directory,'art-result.json'),JSON.stringify({checks,updatedOutfits:updated,originalAspectPreserved:true,transparentCoverAndPose:true,existingHalfSpeedMotion:true,nativeActionsTested:false},null,2))
  return
 }
 if(process.env.TOO_WARDROBE_CHECK_SCOPE==='graphics'){
  await click('[title="图零零桌面"]');await theme('light');await verifyGraphics()
  writeFileSync(join(directory,'graphics-result.json'),JSON.stringify({solidWebGL:true,idleRenderingCapped:true,automaticContextRecovery:true,manualRetry:true,nativeActionsTested:false},null,2))
  return
 }
 assert.equal(core.snapshot().desktop.catalogVersion,1);assert.equal(core.snapshot().desktop.characterAssetIds.length,6)
 const before=core.snapshot().desktop
 const checks=[]
 for(const [width,height] of [[1320,900],[1060,720],[1600,1000]]){
  main.setSize(width,height);await delay(200)
  await click('[title="我的壁纸"]');const ordinary=await geometry()
  await click('[title="图零零桌面"]');assert.deepEqual(await geometry(),ordinary)
  for(const mode of ['light','dark']){
   await theme(mode);assert.deepEqual(await geometry(),ordinary)
   assert(await js(`document.querySelector('.character-showroom').innerText.includes('衬衣')`))
   assert(await js(`document.documentElement.scrollWidth===window.innerWidth`))
   assert(await js(`(()=>{const grid=document.querySelector('.wardrobe-grid'),r=grid.getBoundingClientRect(),tiles=[...grid.querySelectorAll('.wardrobe-tile')].map(e=>e.getBoundingClientRect());return tiles.length===9&&new Set(tiles.map(t=>Math.round(t.x))).size===3&&new Set(tiles.map(t=>Math.round(t.y))).size===3&&tiles.every(t=>t.top>=r.top&&t.bottom<=r.bottom+1)&&grid.scrollHeight<=grid.clientHeight+1})()`),'All nine outfits fit in three rows and three columns')
   const lobby=await lobbyGeometry()
   await capture(`closet-${width}-${mode}`)
   await click('.character-content-open')
   const contentBounds=await contentGeometry()
   assert(await js(`(()=>{const p=document.querySelector('.desktop-player').getBoundingClientRect(),b=document.querySelector('.character-secondary-actions').getBoundingClientRect();return b.bottom<=p.top&&b.top>=44})()`),'Actions remain above the player')
   await click('.character-tabs [role="tab"]:nth-child(2)');assert.deepEqual(await contentGeometry(),contentBounds,'Daily/event tabs keep content and action geometry');assert.deepEqual(await lobbyGeometry(),lobby,'Tabs keep stage and rail geometry')
   await capture(`events-${width}-${mode}`)
   await click('.character-tabs [role="tab"]:first-child')
   const pickedName=await js("document.querySelector('.character-content-item:nth-child(2) strong').textContent")
   await click('.character-content-item:nth-child(2)');assert.equal(await js("document.querySelector('.character-selection-name strong').textContent"),pickedName)
   await capture(`content-panel-${width}-${mode}`)
   await click('.character-content-item:first-child')
   await click('#wardrobe-panel-tab-closet');assert.deepEqual(await lobbyGeometry(),lobby,'Closet/content panels keep the same stage and rail')
   await settled('shirt-v1')
   assert(await js(`(()=>{const s=document.querySelector('.character-stage'),c=s.querySelector('canvas');return s.dataset.engine==='three'&&c.width>0&&c.height>0&&getComputedStyle(c).filter==='none'})()`),'Local WebGL scene loads without recoloring character media')
   assert.equal(await js('document.querySelector(".character-stage").dataset.playbackRate'),'0.5')
   assert(await js(`(()=>{const r=document.querySelector('.character-stage-controls').getBoundingClientRect();return [...document.querySelectorAll('.character-stage-controls>*,.character-stage-views>button')].every(e=>{const b=e.getBoundingClientRect();return b.left>=r.left-1&&b.right<=r.right+1&&b.top>=r.top-1&&b.bottom<=r.bottom+1})})()`),'View and motion controls fit without changing the stage')
   await capture(`shirt-${width}-${mode}`)
   await click('.wardrobe-collapse');await delay(700)
   assert(await js(`document.querySelector('.wardrobe-rail').inert`),'Closed wardrobe cannot receive keyboard focus')
   assert(Number(await js(`document.querySelector('.character-stage').dataset.drawer`))<.01,'Character moves back to centre')
   assert.deepEqual(await geometry(),ordinary,'Drawer never changes the shared shell')
   await capture(`immersive-${width}-${mode}`)
   await click('.wardrobe-drawer-toggle');await delay(700)
   assert(Number(await js(`document.querySelector('.character-stage').dataset.drawer`))>.99,'Character makes space for wardrobe')
   assert.deepEqual(await lobbyGeometry(),lobby,'Opening wardrobe restores the same content geometry')
   await click('[aria-label="打开播放列表"]')
   assert(await js(`(()=>{const r=document.querySelector('.desktop-queue').getBoundingClientRect();return r.left>=0&&r.top>=44&&r.bottom<=innerHeight-24})()`))
   await capture(`playlist-${width}-${mode}`);await click('[aria-label="关闭播放列表"]')
   await click('[aria-label="播放选项"]');await capture(`player-options-${width}-${mode}`)
   assert(await js(`(()=>{const r=document.querySelector('.desktop-playback-options').getBoundingClientRect();return r.left>=0&&r.top>=44&&r.bottom<=innerHeight-24})()`),'Playback options stay within the window')
   await js("document.querySelector('dialog').dispatchEvent(new Event('cancel',{cancelable:true}))");await delay(100)
   checks.push({width,height,theme:mode,fixedShell:true})
  }
 }
 assert.deepEqual(core.snapshot().desktop,before,'Browsing and changing theme must never activate playback')
 const input=async(selector:string,value:string)=>{await js(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}))})()`);await delay(160)}
 const select=async(selector:string,value:string)=>{await js(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(160)}
 const stable=await lobbyGeometry()
 await click('[aria-label="收藏衬衣"]');assert.deepEqual(core.snapshot().desktop.favoriteOutfitIds,['shirt-v1'])
 assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),9,'Personal favorites do not narrow the fixed collection')
 await click('[aria-label="取消收藏衬衣"]');assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),9,'Unfavoriting keeps the curated outfit visible')
 assert.equal(await js('document.querySelectorAll(".wardrobe-favorites-only").length'),0)
 await click('[aria-label="搜索衣橱"]')
 await input('[aria-label="搜索装扮"]','夜读');assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),0,'Search never reveals hidden outfits')
 await input('[aria-label="搜索装扮"]','晴日学园');assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),1)
 await input('[aria-label="搜索装扮"]','不存在');assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),0)
 await click('[aria-label="关闭装扮搜索"]')
 await select('[aria-label="装扮系列"]','运动');assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),Math.min(9,visibleCharacterOutfits.filter(o=>o.series==='运动').length))
 await select('[aria-label="装扮系列"]','all')
 assert.deepEqual(await lobbyGeometry(),stable,'Wardrobe filters preserve detail geometry')
 assert.deepEqual(core.snapshot().desktop,before,'Favorites and filters never change playback or selection')
 await click('.character-content-open');await click('.character-content-item:nth-child(2)')
 const selectedName=await js("document.querySelector('.character-selection-name strong').textContent")
 await click('[aria-label="搜索本套内容"]');await input('[aria-label="搜索桌面内容"]','没有匹配内容')
 assert.equal(await js('document.querySelectorAll(".character-content-item").length'),0)
 assert.equal(await js("document.querySelector('.character-selection-name strong').textContent"),selectedName,'Searching never silently changes selected content')
 await click('[aria-label="关闭内容搜索"]');await click('#wardrobe-panel-tab-closet');await click('#wardrobe-panel-tab-content')
 assert.equal(await js("document.querySelector('.character-selection-name strong').textContent"),selectedName,'Panel switches preserve content selection')
 await click('.character-content-item:first-child');await click('#wardrobe-panel-tab-closet')
 await click('[aria-label="森野漫游装扮"]');await click('#wardrobe-panel-tab-content')
 assert.equal(await js('document.querySelectorAll(".character-apply,.character-add,.character-preview-button").length'),0,'Outfits without media show no disabled action clutter')
 await capture('empty-content-panel');await click('#wardrobe-panel-tab-closet');await click('[aria-label="衬衣装扮"]')
 assert.equal(characterOutfits.length,60)
 const browseState=core.snapshot().desktop.profiles
 for(let page=1;page<=Math.ceil(visibleCharacterOutfits.length/9);page++){
  if(page>1)await click('[aria-label="下一页装扮"]')
  const pageOutfits=visibleCharacterOutfits.slice((page-1)*9,page*9)
  assert.equal(await js('document.querySelectorAll(".wardrobe-tile").length'),pageOutfits.length)
  for(const outfit of pageOutfits){
   await click('[aria-label="'+outfit.name+'装扮"]');await settled(outfit.id)
   assert.equal(core.snapshot().desktop.selectedOutfitId,outfit.id)
   assert.equal(await js('document.querySelector(".character-stage").dataset.outfit'),outfit.id)
   assert.equal(await js('document.querySelector(".character-stage").dataset.turning'),'false')
   assert(await js(`[...document.querySelectorAll('.wardrobe-art img')].every(i=>i.complete&&i.naturalWidth>0)`),'All covers decode')
   assert(await js(`(()=>{const s=document.querySelector('.character-stage');return s.dataset.state==='ready'&&Number(s.dataset.cacheSize)<=5&&Number(s.dataset.gpuTextures)<=24})()`),'Ready scene stays within the nearby texture budget')
   assert.equal(await js('Number(document.querySelector(".character-content").dataset.count)'),outfit.id==='shirt-v1'?3:0,'New art must not invent playable content')
   assert.deepEqual(core.snapshot().desktop.profiles,browseState)
   await capture('collection-'+outfit.id)
  }
 }
 for(let page=Math.ceil(visibleCharacterOutfits.length/9);page>1;page--)await click('[aria-label="上一页装扮"]')
 await click('[aria-label="衬衣装扮"]');await settled('shirt-v1')
 // Real renderer: a new choice during movement must end at that choice.
 await click('[aria-label="森野漫游装扮"]');await click('[aria-label="晴日学园装扮"]');await settled('academy-v1')
 assert.equal(await js('document.querySelector(".character-stage").dataset.outfit'),'academy-v1')
 await click('[aria-label="衬衣装扮"]');await settled('shirt-v1')
 await click('[aria-label="重播换装动画"]');await settled('shirt-v1')
 assert.equal(await js('document.querySelector(".character-stage").dataset.outfit'),'shirt-v1')
 assert.equal(await js('document.querySelector(".character-stage").dataset.turning'),'false')
 main.setSize(1320,900);await theme('light')
 // Capture the actual moving composition, not only settled portraits.
 await js(`(()=>{window.__wardrobeSamples=[];const until=performance.now()+2600;const sample=()=>{const s=document.querySelector('.character-stage'),c=s.querySelector('canvas');window.__wardrobeSamples.push({time:performance.now(),rotation:Number(s.dataset.rotation),camera:Number(s.dataset.cameraDepth),renderMs:Number(s.dataset.renderMs),outfit:s.dataset.outfit,opacity:getComputedStyle(c).opacity});if(performance.now()<until)requestAnimationFrame(sample)};requestAnimationFrame(sample);document.querySelector('[aria-label="森野漫游装扮"]').click()})()`)
 for(let frame=0;frame<10;frame++){await delay(90);writeFileSync(join(directory,'motion-'+frame+'.png'),(await main.webContents.capturePage()).toPNG())}
 await settled('forest-v1')
 const motionSamples=await js('window.__wardrobeSamples')
 assert(motionSamples.length>15,'Spatial motion advances through real renderer frames')
 assert(motionSamples.some((s:{rotation:number})=>Math.abs(s.rotation)>158),'Back face is actually shown')
 assert(motionSamples.some((s:{camera:number})=>s.camera>20),'Camera follows the fused dolly motion')
 assert(motionSamples.every((s:{opacity:string})=>s.opacity==='1'),'Character is not crossfaded')
 assert.equal(await js('document.querySelector(".character-stage").dataset.outfit'),'forest-v1')
 writeFileSync(join(directory,'wardrobe-motion-samples.json'),JSON.stringify(motionSamples,null,2))
 const stageGeometry=await lobbyGeometry()
 for(const mode of ['light','dark']){
  await theme(mode)
  assert.equal(await js('document.querySelector(".character-stage").dataset.view'),'front')
  assert.equal(await js('document.querySelector(".character-stage").dataset.intensity'),'lively')
  assert.equal(await js('document.querySelectorAll(".character-stage-views,[aria-label=换装动感]").length'),0)
  assert.deepEqual(await lobbyGeometry(),stageGeometry)
  await capture('fusion-'+mode+'-front')
 }
 await click('[aria-label="重播换装动画"]');await settled('forest-v1')
 assert.deepEqual(core.snapshot().desktop.profiles,browseState,'Wardrobe motion does not change playback')
 main.webContents.debugger.attach('1.3')
 try{
  await main.webContents.debugger.sendCommand('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});await delay(100)
  await click('[aria-label="晴日学园装扮"]');await settled('academy-v1')
  assert.equal(await js('document.querySelector(".character-stage").dataset.outfit'),'academy-v1')
  assert.equal(await js('document.querySelector(".character-stage").dataset.turning'),'false')
  assert(await js('document.querySelector("[aria-label=重播换装动画]").disabled'))
  const reducedFrames=await js('document.querySelector(".character-stage").dataset.frames')
  await delay(350);assert.equal(await js('document.querySelector(".character-stage").dataset.frames'),reducedFrames,'Reduced motion stops idle rendering')
  await click('[aria-label="衬衣装扮"]')
  await main.webContents.debugger.sendCommand('Emulation.setEmulatedMedia',{features:[]})
 }finally{main.webContents.debugger.detach()}

 await verifyGraphics()
 await click('#wardrobe-panel-tab-content')
 await click('.character-preview-button');await js(`document.querySelector('.viewer-monitor video').play()`)
 // Observe decoded playback rather than assuming a cold hardware decoder starts within one second.
 let videoState:{time:number;width:number;ready:number;paused:boolean;error:string|null}|undefined
 for(let attempt=0;attempt<32;attempt++){
  await delay(250)
  videoState=await js(`(()=>{const v=document.querySelector('.viewer-monitor video');return {time:v.currentTime,width:v.videoWidth,ready:v.readyState,paused:v.paused,error:v.error?.message||null}})()`)
  if(videoState!.error||(videoState!.time>0&&videoState!.width>0))break
 }
 writeFileSync(join(directory,'video-playback-result.json'),JSON.stringify(videoState,null,2))
 assert(videoState&&videoState.time>0&&videoState.width>0&&!videoState.error,'Actual shirt video decodes and advances: '+JSON.stringify(videoState))
 await capture('shirt-video-playing');await js(`document.querySelector('dialog').dispatchEvent(new Event('cancel',{cancelable:true}))`);await delay(180)
 await click('#wardrobe-panel-tab-closet')
 for(const id of ['forest-v1','academy-v1','shirt-v1']){
  const name=id==='forest-v1'?'森野漫游':id==='academy-v1'?'晴日学园':'衬衣'
  await click('[aria-label="'+name+'装扮"]')
  assert.equal(core.snapshot().desktop.selectedOutfitId,id)
  assert.equal(await js('Number(document.querySelector(".character-content").dataset.count)'),id==='shirt-v1'?3:0)
  assert.deepEqual(core.snapshot().desktop.profiles,before.profiles)
  await capture('outfit-'+id)
 }
 await click('#wardrobe-panel-tab-content');await click('[aria-label="管理内容"]')
 const assignedId=core.snapshot().assets.find(a=>core.snapshot().desktop.characterAssetIds.includes(a.id))!.id
 await js(`(()=>{const s=document.querySelector('.outfit-manager-row select');s.value='forest-v1';s.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(200)
 assert.equal(core.snapshot().desktop.outfitAssignments.find(a=>a.item.id===assignedId)?.outfitId,'forest-v1')
 for(const value of ['light','dark']){await theme(value);await capture('outfit-manager-'+value)}
 await click('[aria-label="关闭装扮内容管理"]');await click('#wardrobe-panel-tab-closet');await click('[aria-label="森野漫游装扮"]');assert.equal(await js('Number(document.querySelector(".character-content").dataset.count)'),1)
 await click('#wardrobe-panel-tab-content');await click('[aria-label="管理内容"]');await js(`(()=>{const s=document.querySelector('.outfit-manager-row select');s.value='shirt-v1';s.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(200)
 await click('[aria-label="关闭装扮内容管理"]');await click('#wardrobe-panel-tab-closet');await click('[aria-label="衬衣装扮"]');await click('#wardrobe-panel-tab-content');await theme('light')
 assert.deepEqual(core.snapshot().desktop.profiles,before.profiles)
 const original=core.snapshot().desktop.profiles.tuling.playlists[0]
 await click('[aria-label="打开播放列表"]');await click('[aria-label="新建播放列表"]')
 await js(`(()=>{const e=document.querySelector('[aria-label="播放列表名称"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'晚间陪伴');e.dispatchEvent(new Event('input',{bubbles:true}))})()`);await delay(80)
 await click('.playlist-name-form [type="submit"]')
 let profile=core.snapshot().desktop.profiles.tuling;assert.equal(profile.playlists.length,2);assert.equal(profile.playlists.find(p=>p.id===profile.selectedPlaylistId)?.name,'晚间陪伴')
 await click('[aria-label="关闭播放列表"]');await click('.character-add:not(:disabled)');await click('.character-tabs [role="tab"]:nth-child(2)');await click('.character-add:not(:disabled)')
 profile=core.snapshot().desktop.profiles.tuling;assert.equal(profile.playlists.find(p=>p.id===profile.selectedPlaylistId)?.items.length,2)
 await click('[aria-label="打开播放列表"]');const list=profile.playlists.find(p=>p.id===profile.selectedPlaylistId)!
 await click('.queue-row:first-child .queue-row-actions button:nth-child(2)');assert.deepEqual(core.snapshot().desktop.profiles.tuling.playlists.find(p=>p.id===profile.selectedPlaylistId)!.items,[...list.items].reverse())
 await capture('playlist-mixed');await click('.queue-row:first-child .queue-row-actions button:last-child');assert.equal(core.snapshot().desktop.profiles.tuling.playlists.find(p=>p.id===profile.selectedPlaylistId)!.items.length,1)
 await click('[aria-label="删除播放列表"]');assert.deepEqual(core.snapshot().desktop.profiles.tuling.playlists,[original])
 await click('[aria-label="关闭播放列表"]');await click('[aria-label="显示器设置"]');await delay(1000)
 const placementBefore=core.snapshot().desktop
 assert(await js(`document.querySelectorAll('.screen-display image').length>0`),'Configured wallpaper preview is visible')
 for(const [w,h] of [[1060,720],[1320,900],[1600,1000]]){
  main.setSize(w,h);await delay(150)
  for(const value of ['light','dark']){await theme(value);await capture(`display-${w}-${value}`);assert(await js(`(()=>{const r=document.querySelector('.display-apply-footer .primary').getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight})()`))}
 }
 await click('.visual-layout-options [role="radio"]:nth-child(3)');await capture('display-span-preview')
 await click('.visual-layout-options [role="radio"]:nth-child(4)');await click('.screen-display:last-child');await click('.visual-fit-options [role="radio"]:nth-child(2)');await capture('display-independent-preview')
 assert.deepEqual(core.snapshot().desktop,placementBefore,'Placement drafts do not affect desktop before Apply')
 await js(`document.querySelector('dialog').dispatchEvent(new Event('cancel',{cancelable:true}))`);await delay(150)
 await click('[title="演出编辑器"]');assert(await js(`document.body.innerText.includes('擦擦 V1.0')`))
 assert.equal(core.snapshot().desktop.activeMode,null);assert.equal(core.snapshot().event.phase,'idle')
 writeFileSync(join(directory,'desktop-result.json'),JSON.stringify({checks,outfitsDecoded:visibleCharacterOutfits.length,nineGridPages:Math.ceil(visibleCharacterOutfits.length/9),curatedVisibilityIndependentOfFavorites:true,hiddenOutfitsExcludedFromSearch:true,spatialSwitchAndRetarget:true,solidWebGL:true,boundedTextures:true,idleRenderingCapped:true,modalAndReducedMotionPause:true,immersiveDrawer:true,contextRecovery:true,noInventedMedia:true,wardrobeFavoritesAndFilters:true,stableWardrobeDetail:true,outfitSwitchAndAssignment:true,realShirtVideoDecoded:true,playlistCrudAndOrder:true,separateLists:true,noPlaybackFromNavigation:true,nativeActionsTested:false,configuredWallpaperPreview:true,visualPlacementThemesAndSizes:true,placementDraftIsolated:true},null,2))
}
