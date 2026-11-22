import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { desktopCapturer, screen, type BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { WallpaperBackend } from '../../../packages/integrations/lively.ts'
import type { EventCoordinator } from '../../../packages/events/coordinator.ts'
import type { PublishedEvent } from '../../../packages/contracts/index.ts'
import type { InteractionLauncher } from './interaction-launcher.ts'

const delay=(ms:number)=>new Promise(r=>setTimeout(r,ms))
// Disposable data, real preload/main/renderer and native window parenting. No native event, mouse lock or OS wallpaper change.
// Since 11-09 the chat / interaction menu lives in a separate normal top-level panel window, never in the desktop-child orb.
// With TOO_DESKTOP_HOST=1 both are desktop host proxies (docs/contracts/desktop-host-v1.md): page captures come whole and are cropped here.
type Rect={x:number;y:number;width:number;height:number}
export async function runInteractionCheck(main:BrowserWindow,core:Application,directory:string,backend:WallpaperBackend,launcher:InteractionLauncher,changed:()=>void){
 const original={apply:backend.apply,settings:backend.settings,stop:backend.stop,trigger:core.events.trigger,cancel:core.events.cancel}
 backend.apply=async()=>{};backend.settings=async()=>{};backend.stop=async()=>{}
 let busy=false;const triggered:PublishedEvent[]=[]
 Object.defineProperty(core.events,'busy',{configurable:true,get:()=>busy})
 core.events.trigger=(async r=>{busy=true;triggered.push(r);core.events.state={phase:'running',name:r.spec.name,revisionId:r.revisionId};changed()}) as EventCoordinator['trigger']
 core.events.cancel=async()=>{busy=false;core.events.state={phase:'idle',outcome:'cancelled'};changed()}
 const js=(code:string)=>main.webContents.executeJavaScript(code)
 const click=async(selector:string)=>{await js(`document.querySelector(${JSON.stringify(selector)}).click()`);await delay(180)}
 const wait=async(condition:()=>boolean|Promise<boolean>,label:string,tries=70)=>{for(let i=0;i<tries;i++){if(await condition())return;await delay(100)}throw new Error('等待失败：'+label)}
 const capture=async(win:BrowserWindow,rect?:Rect)=>{
  const image=await win.webContents.capturePage();if(!rect)return image
  const scale=image.getSize().width/Math.max(1,await win.webContents.executeJavaScript('innerWidth') as number)
  return image.crop({x:Math.round(rect.x*scale),y:Math.round(rect.y*scale),width:Math.round(rect.width*scale),height:Math.round(rect.height*scale)})
 }
 try{
  main.show();main.focus()
  await wait(()=>js('!!document.querySelector(".desktop-player")'),'player')
  assert((await core.request({type:'desktop.outfit.apply',outfitId:'shirt-v1',target:{scope:'single',displayId:core.snapshot().displays.find(d=>d.primary)!.id}})).ok)
  // Pause autoplay clock for deterministic screenshots without pausing the daily media.
  await core.request({type:'desktop.autoplay',mode:'tuling',enabled:false})
  await wait(()=>!!launcher.window?.isVisible(),'desktop orb')
  const orb=launcher.window!,orbJs=(code:string)=>orb.webContents.executeJavaScript(code)
  await wait(()=>orbJs('!!document.querySelector(".interaction-orb")'),'orb renderer')
  const inspection=await launcher.inspect() as {child:boolean;topmost:boolean;parentClass:string;rootClass:string;rect:number[];client:number[];expectedRect:{x:number;y:number;width:number;height:number};expectedBall:{x:number;y:number;width:number;height:number}}
  assert(inspection.child&&!inspection.topmost&&inspection.parentClass==='SHELLDLL_DefView','A real desktop child above icons, below applications')
  const matches=(v:typeof inspection)=>{assert.deepEqual(v.rect,[v.expectedRect.x,v.expectedRect.y,v.expectedRect.x+v.expectedRect.width,v.expectedRect.y+v.expectedRect.height],'Native physical rect matches Electron monitor/work-area conversion');assert.deepEqual(v.client,[0,0,v.expectedRect.width,v.expectedRect.height],'The client surface has no nonclient frame')}
  matches(inspection)
  const pointerClick=async(target:BrowserWindow,x:number,y:number)=>{
    target.webContents.sendInputEvent({type:'mouseMove',x,y})
    target.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,x,y});await delay(80)
    target.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x,y});await delay(180)
  }
  const panelWindow=()=>launcher.windows.find(w=>w!==orb)
  const panelJs=(code:string)=>panelWindow()!.webContents.executeJavaScript(code)
  const tabNames={chat:'聊聊',interactions:'互动',idle:'待机'}
  const openPanel=async(tab:'chat'|'interactions'|'idle')=>{
    await orbJs(`window.too.interactionUi({type:'panel',open:true,tab:${JSON.stringify(tab)}})`)
    await wait(async()=>!!panelWindow()?.isVisible()&&await panelJs(`!!document.querySelector('.companion-popover')&&document.querySelector('.companion-tabs [aria-pressed="true"]')?.textContent===${JSON.stringify(tabNames[tab])}`),'panel '+tab,150)
  }
  const closePanel=async()=>{await orbJs("window.too.interactionUi({type:'panel',open:false})");await wait(()=>!panelWindow()?.isVisible(),'panel closes')}
  const orbPoint=await orbJs(`(()=>{const r=document.querySelector('.interaction-orb').getBoundingClientRect();return {x:Math.round(r.x+28),y:Math.round(r.y+28)}})()`)
  await pointerClick(orb,orbPoint.x,orbPoint.y)
  // The click opens the separate panel window; the orb itself keeps no menu.
  await wait(async()=>!!panelWindow()?.isVisible()&&await panelJs('!!document.querySelector(".companion-popover .companion-tabs")'),'orb pointer click opens panel',150)
  assert.equal(await orbJs('document.querySelector(".interaction-orb").getAttribute("aria-expanded")'),'true','The orb shows its panel as open')
  assert.equal(await orbJs('!!document.querySelector(".companion-popover,.interaction-menu")'),false,'The desktop-child orb never holds the menu or the text composer')
  assert.equal(await panelJs('!!document.querySelector(".interaction-orb")'),false,'The panel has no second orb')
  assert.equal(await orbJs('document.visibilityState'),'visible','Native show activates renderer visibility')
  await closePanel()
  await click('[aria-label="森野漫游装扮"]')
  const checks=[]
  for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
   main.setSize(width,height);await delay(150)
   for(const theme of ['light','dark']){
    await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(theme)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(180)
    const before=await js(`(()=>{const r=document.querySelector('.desktop-player').getBoundingClientRect();return [r.x,r.y,r.width,r.height]})()`)
    await click('[aria-label="打开互动菜单"]')
    assert.deepEqual(await js(`(()=>{const r=document.querySelector('.desktop-player').getBoundingClientRect();return [r.x,r.y,r.width,r.height]})()`),before)
    assert(await js(`(()=>{const r=document.querySelector('.desktop-interaction-popover').getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.top>=44&&r.bottom<=innerHeight&&document.querySelectorAll('.interaction-item').length===3&&document.querySelector('.interaction-menu header').innerText.includes('衬衣')})()`),'Pool follows enabled outfit and menu stays in window')
    writeFileSync(join(directory,`interaction-player-${width}-${theme}.png`),(await main.webContents.capturePage()).toPNG())
    await click('[aria-label="关闭互动菜单"]')
    await openPanel('interactions')
    assert.equal(await orbJs('document.documentElement.dataset.theme'),theme,'Orb and main window share the real theme')
    assert.equal(await panelJs('document.documentElement.dataset.theme'),theme,'Panel and main window share the real theme')
    assert.equal(await panelJs('document.querySelectorAll(".companion-interactions:not([hidden]) .interaction-item").length'),3,'Panel pool follows the enabled outfit')
    assert(await panelJs(`document.querySelector('.companion-interactions:not([hidden]) .interaction-menu header').innerText.includes('衬衣')`),'Panel names the enabled outfit, not the browsed one')
    const popupInspection=await launcher.inspect() as typeof inspection
    assert(popupInspection.child&&!popupInspection.topmost&&popupInspection.parentClass==='SHELLDLL_DefView')
    matches(popupInspection)
    writeFileSync(join(directory,`interaction-orb-${width}-${theme}.png`),(await capture(orb)).toPNG())
    writeFileSync(join(directory,`interaction-panel-${width}-${theme}.png`),(await capture(panelWindow()!)).toPNG())
    await closePanel()
    checks.push({width,height,theme,stablePlayer:true,currentOutfitPool:true,desktopChild:true})
   }
  }
  for(const command of [{type:'snapshot'},{type:'desktop.stop'},{type:'assets.import'}]){
   const reply=await orbJs(`window.too.request(${JSON.stringify(command)})`);assert.equal(reply.code,'forbidden')
  }
  assert.equal((await js("window.too.interactionUi({type:'panel',open:true})")).code,'forbidden')
  assert.equal((await orbJs("window.too.interactionUi({type:'drag-update',hwnd:123})")).code,'invalid_request')
  const placements=[]
  for(const display of screen.getAllDisplays())for(const corner of [{x:0,y:0},{x:1,y:1}]){
    const reply=await orbJs(`window.too.request({type:'desktop.interaction.widget',patch:{position:${JSON.stringify({displayId:String(display.id),...corner})}}})`);assert(reply.ok)
    await wait(async()=>{const v=await launcher.inspect() as typeof inspection;return JSON.stringify(v.rect)===JSON.stringify([v.expectedRect.x,v.expectedRect.y,v.expectedRect.x+v.expectedRect.width,v.expectedRect.y+v.expectedRect.height])},'orb corner physical placement')
    await openPanel('chat');await delay(150)
    const v=await launcher.inspect() as typeof inspection;matches(v)
    // The panel is a top-level window placed next to the orb: it stays inside the orb's work area and its page fits it.
    const panel=panelWindow()!,bounds=panel.getBounds(),orbArea=screen.getDisplayMatching(screen.screenToDipRect(null,v.expectedBall)).workArea
    const viewport=await panelJs(`(()=>{const r=document.querySelector('.companion-popover').getBoundingClientRect();return {top:r.top,left:r.left,right:r.right,bottom:r.bottom,innerWidth,innerHeight,ratio:devicePixelRatio}})()`)
    const inside=bounds.x>=orbArea.x&&bounds.y>=orbArea.y&&bounds.x+bounds.width<=orbArea.x+orbArea.width&&bounds.y+bounds.height<=orbArea.y+orbArea.height
    if(!inside||!(viewport.top>=0&&viewport.left>=0&&viewport.right<=viewport.innerWidth+1&&viewport.bottom<=viewport.innerHeight+1)){
      writeFileSync(join(directory,'edge-failure.json'),JSON.stringify({display,corner,native:v,panel:bounds,orbArea,viewport},null,2));writeFileSync(join(directory,'edge-failure.png'),(await capture(panel)).toPNG());assert.fail('Panel stays inside the work area at each screen edge: '+JSON.stringify({bounds,orbArea,viewport}))
    }
    placements.push({displayId:display.id,scaleFactor:display.scaleFactor,corner,physicalRect:v.rect,panel:bounds})
    await closePanel()
  }
  // capturePage can paint a hidden Chromium surface. Verify the actual desktop compositor too.
  // Use the second desktop where available, away from the check's main window. Never hide other apps.
  const exposedDisplay=screen.getAllDisplays().find(d=>d.id!==screen.getPrimaryDisplay().id)||screen.getPrimaryDisplay()
  await core.request({type:'desktop.interaction.widget',patch:{position:{displayId:String(exposedDisplay.id),x:1,y:1}}})
  main.minimize();await delay(300)
  async function desktopPixels(label:string){
    const i=await launcher.inspect() as typeof inspection
    const sources=await desktopCapturer.getSources({types:['screen'],thumbnailSize:{width:4096,height:4096}})
    const source=sources.find(s=>s.display_id===String(exposedDisplay.id))!
    const size=source.thumbnail.getSize(),bounds=screen.dipToScreenRect(null,exposedDisplay.bounds)
    const actual=source.thumbnail.crop({x:Math.round((i.expectedBall.x-bounds.x)*size.width/bounds.width),y:Math.round((i.expectedBall.y-bounds.y)*size.height/bounds.height),width:Math.round(i.expectedBall.width*size.width/bounds.width),height:Math.round(i.expectedBall.height*size.height/bounds.height)}).resize({width:56,height:56})
    const orbBounds=await orbJs(`(()=>{const r=document.querySelector('.interaction-orb').getBoundingClientRect();return {x:Math.round(r.x),y:Math.round(r.y),width:56,height:56}})()`)
    const expected=(await capture(orb,orbBounds)).resize({width:56,height:56})
    writeFileSync(join(directory,`interaction-desktop-${label}.png`),actual.toPNG())
    writeFileSync(join(directory,`interaction-expected-${label}.png`),expected.toPNG())
    // Desktop thumbnails resample the avatar's fine line art differently from capturePage, so compare both at
    // 28×28: on 11-20 the visible orb scored 0.91 here (0.77 at 56×56) and an absent surface scores ~0.
    const a=actual.resize({width:28,height:28,quality:'better'}).toBitmap(),e=expected.resize({width:28,height:28,quality:'better'}).toBitmap();let samples=0,matches=0
    for(let y=4;y<24;y++)for(let x=4;x<24;x++){
      const k=(y*28+x)*4;if(e[k+3]<250)continue;samples++
      if(Math.max(Math.abs(a[k]-e[k]),Math.abs(a[k+1]-e[k+1]),Math.abs(a[k+2]-e[k+2]))<32)matches++
    }
    const ratio=matches/Math.max(1,samples)
    assert(samples>100&&ratio>0.8,`Actual desktop must contain the orb, not only a painted hidden renderer (${label}: ${ratio})`)
    return {label,samples,ratio,sourceSize:size,rect:i.rect}
  }
  const pixels=[await desktopPixels('initial')]
  const stable=await launcher.inspect() as typeof inspection,frames=[]
  assert.equal(await orbJs('document.querySelector(".interaction-orb img").draggable'),false,'No rectangular native image drag ghost')
  for(const open of [true,false,true,false]){
    await orbJs(`window.too.interactionUi({type:'panel',open:${open}})`)
    for(const ms of [0,16,32,80]){
      if(ms)await delay(ms)
      const v=await launcher.inspect() as typeof inspection
      assert.deepEqual(v.rect,stable.rect,'Menu toggle does not resize or move the compositor canvas')
      assert.deepEqual(v.expectedBall,stable.expectedBall,'Orb remains at the same desktop position')
      const b=await orbJs(`(()=>{const r=document.querySelector('.interaction-orb').getBoundingClientRect();return {x:Math.round(r.x),y:Math.round(r.y),width:56,height:56}})()`)
      const frame=(await capture(orb,b)).resize({width:56,height:56}),bitmap=frame.toBitmap()
      for(const [x,y] of [[0,0],[55,0],[0,55],[55,55]])assert.equal(bitmap[(y*56+x)*4+3],0,'Orb corners stay transparent while toggling')
      writeFileSync(join(directory,`interaction-toggle-${frames.length}.png`),frame.toPNG());frames.push({open,ms})
    }
  }
  pixels.push(await desktopPixels('after-menu-toggles'))
  const savedDesktop=JSON.stringify(core.snapshot().desktop)
  launcher.setSuspended(true);assert(!orb.isVisible(),'Loading hides the orb')
  launcher.setSuspended(false);await wait(()=>orb.isVisible(),'Loading restores the orb');await delay(200)
  pixels.push(await desktopPixels('after-loading'))
  assert.equal(JSON.stringify(core.snapshot().desktop),savedDesktop,'Loading presentation does not change desktop settings')
  main.restore();main.focus();await delay(100)
  await core.request({type:'desktop.interaction.widget',patch:{position:null}});await delay(150)
  const before=core.snapshot().desktop
  await click('[aria-label="打开互动菜单"]');await click('.interaction-item')
  assert.equal(triggered.length,1);assert.deepEqual(core.snapshot().desktop,before)
  await wait(()=>!orb.isVisible(),'hide during event')
  const concurrent=await js(`window.too.request({type:'desktop.interaction.trigger',outfitId:'shirt-v1',eventId:${JSON.stringify(triggered[0].spec.id)}})`)
  assert.equal(concurrent.code,'busy');assert.equal(triggered.length,1)
  busy=false;core.events.state={phase:'idle',outcome:'completed'};await core.desktop.tick();changed()
  assert.deepEqual(core.snapshot().desktop,before);await wait(()=>orb.isVisible(),'return after completion')
  await openPanel('interactions');await delay(180)
  const itemPoint=await panelJs(`(()=>{const r=document.querySelector('.companion-interactions:not([hidden]) .interaction-item').getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+20)}})()`)
  await pointerClick(panelWindow()!,itemPoint.x,itemPoint.y);await wait(()=>triggered.length===2,'panel pointer trigger')
  await wait(()=>!panelWindow()?.isVisible(),'panel hides during the event')
  assert.deepEqual(core.snapshot().desktop,before)
  await core.request({type:'event.cancel'});await wait(()=>orb.isVisible(),'return after cancel')
  assert.deepEqual(core.snapshot().desktop.profiles.tuling.current,before.profiles.tuling.current)
  await core.request({type:'desktop.interaction.widget',patch:{enabled:false}});assert(!orb.isVisible())
  await core.request({type:'desktop.interaction.widget',patch:{enabled:true}});await wait(()=>orb.isVisible(),'re-enable orb')
  await core.request({type:'desktop.interaction.widget',patch:{position:{displayId:String(exposedDisplay.id),x:1,y:1}}});main.minimize();await delay(300)
  pixels.push(await desktopPixels('after-event-and-toggle'))
  await core.request({type:'desktop.play',mode:'wallpaper',item:before.profiles.tuling.current!});await delay(100);assert(!orb.isVisible())
  writeFileSync(join(directory,'interaction-result.json'),JSON.stringify({checks,placements,pixels,stableToggleFrames:frames,loadingHideRestore:true,actualRendererIPC:true,ownedWindowPointerInput:true,nativeDesktopLayer:inspection,sharedPool:true,oneShotPreservesDaily:true,concurrentRejected:true,eventTimeHidden:true,widgetToggle:true,ordinaryModeHides:true,strictSurfacePermissions:true,separatePanelWindow:true,desktopHost:process.env.TOO_DESKTOP_HOST==='1',nativeMouseActionsTested:false},null,2))
 }finally{
  busy=false;await core.desktop.stop();launcher.dispose();Reflect.deleteProperty(core.events,'busy');Object.assign(core.events,{trigger:original.trigger,cancel:original.cancel});Object.assign(backend,{apply:original.apply,settings:original.settings,stop:original.stop})
 }
}
