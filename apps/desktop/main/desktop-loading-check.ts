import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { desktopCapturer, screen, type BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { LivelyBackend } from '../../../packages/integrations/lively.ts'
import type { DesktopLoadingController } from './desktop-loading.ts'
const delay=(ms:number)=>new Promise<void>(r=>setTimeout(r,ms))
async function wait(check:()=>boolean,label:string){for(let i=0;i<100;i++){if(check())return;await delay(50)}throw new Error(label)}

export async function runDesktopLoadingCheck(main:BrowserWindow,core:Application,directory:string,backend:LivelyBackend,loading:DesktopLoadingController){
  // Isolated media metadata and backend stubs; no real wallpaper changes or input locking.
  backend.ensure=async()=>{};backend.settings=async()=>{};backend.stop=async()=>{}
  let frameReady!:()=>void,entered=false
  backend.apply=async()=>{entered=true;await new Promise<void>(resolve=>frameReady=resolve)}
  const display=core.snapshot().displays.find(d=>d.primary)!,asset=core.store.assets().find(a=>a.kind==='video')!
  assert(asset,'A real bundled video is available')
  const saved=core.store.desktopState();saved.activeMode='wallpaper';saved.profiles.wallpaper.settings.wallpaperId=asset.id;saved.profiles.wallpaper.current={kind:'asset',id:asset.id};core.store.saveDesktopState(saved)
  // The isolated check seeds restart metadata after the shell's first snapshot.
  // Re-read it exactly as a fresh DesktopPlayback instance would at real startup.
  ;(core.desktop as unknown as {value?:unknown}).value=undefined
  let ensureReady!:()=>void,ensuring=false
  backend.ensure=async()=>{ensuring=true;await new Promise<void>(resolve=>ensureReady=resolve)}
  const pending=core.start()
  await wait(()=>ensuring,'Startup loading covers engine initialization')
  assert.equal(loading.windows.length,1);assert(!entered,'Engine not initialized yet')
  ensureReady()
  await wait(()=>entered,'Backend must wait until the pink desktop cover is painted/attached')
  const inspections=await loading.inspect() as {child:boolean;visible:boolean;topmost:boolean;parentClass:string;rect:number[];client:number[];expectedRect:Electron.Rectangle}[]
  function geometry(items:typeof inspections){for(const i of items){assert(i.child&&i.visible&&!i.topmost&&i.parentClass==='SHELLDLL_DefView');assert.deepEqual(i.rect,[i.expectedRect.x,i.expectedRect.y,i.expectedRect.x+i.expectedRect.width,i.expectedRect.y+i.expectedRect.height]);assert.deepEqual(i.client,[0,0,i.expectedRect.width,i.expectedRect.height],'No nonclient border or clipped wallpaper pixels')}}
  geometry(inspections);assert.equal(inspections.length,1)
  const win=loading.windows[0],js=(code:string)=>win.webContents.executeJavaScript(code)
  assert.equal(await js('document.visibilityState'),'visible')
  assert.equal((await js("window.too.request({type:'snapshot'})")).code,'forbidden')
  const colors=[]
  for(const theme of ['light','dark']){
    colors.push(await js(`document.documentElement.dataset.theme='${theme}';getComputedStyle(document.querySelector('.desktop-loading')).backgroundColor`))
    writeFileSync(join(directory,`loading-${theme}.png`),(await win.webContents.capturePage()).toPNG())
  }
  assert.deepEqual(colors,['rgb(255, 237, 244)','rgb(255, 237, 244)'])
  const all=await loading.begin(core.snapshot().displays)
  geometry(await loading.inspect() as typeof inspections)
  assert.equal(loading.windows.length,core.snapshot().displays.length)
  await delay(300)
  const allInspections=await loading.inspect(),viewports=[]
  for(const [i,w] of loading.windows.entries()){
    viewports.push(await w.webContents.executeJavaScript(`({width:innerWidth,height:innerHeight,brand:(()=>{const r=document.querySelector('.desktop-loading-brand').getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height}})()})`))
    writeFileSync(join(directory,`loading-surface-${i}.png`),(await w.webContents.capturePage()).toPNG())
  }
  const sources=await desktopCapturer.getSources({types:['screen'],thumbnailSize:{width:1280,height:720}})
  for(const source of sources)writeFileSync(join(directory,`loading-desktop-${source.display_id}.png`),source.thumbnail.toPNG())
  all();assert.equal(loading.windows.length,1,'Nested release must not dismiss the active apply cover')
  frameReady();await pending;assert.equal(loading.windows.length,0)
  backend.ensure=async()=>{}
  const abort=new AbortController(),cancel=loading.begin([display],abort.signal);abort.abort();(await cancel)();assert.equal(loading.windows.length,0)
  backend.apply=async()=>{throw new Error('test frame decoding failure')}
  const failure=await core.request({type:'desktop.play',mode:'wallpaper',item:{kind:'asset',id:asset.id}})
  assert(!failure.ok);assert.equal(loading.windows.length,0,'Failure and rollback release every cover')
  backend.apply=async()=>{}
  const before=JSON.stringify(core.snapshot().desktop),release=await loading.begin([display]);release()
  assert.equal(JSON.stringify(core.snapshot().desktop),before,'Presentation never mutates playback data')
  writeFileSync(join(directory,'loading-result.json'),JSON.stringify({ok:true,inspections,allInspections,viewports,colors,displays:core.snapshot().displays.length,startup:true,nested:true,cancel:true,failure:true,presentationOnly:true,inputLockTested:false},null,2))
}
