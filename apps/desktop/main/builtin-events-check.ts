import assert from 'node:assert/strict'
import {readFileSync,writeFileSync} from 'node:fs'
import {join} from 'node:path'
import {BrowserWindow} from 'electron'
import type {Application} from '../../../packages/core/application.ts'
import {ensureBuiltinEvents} from '../../../packages/events/builtin.ts'
import {validateFinalCatalog} from '../../../packages/core/builtin-content.ts'
import {outfitContent} from '../../../packages/core/character-catalog.ts'

export async function checkBuiltinEvents(main:BrowserWindow,core:Application,data:string,directory:string){
 const catalog=validateFinalCatalog(JSON.parse(readFileSync(join(directory,'catalog.json'),'utf8'))),before=core.snapshot(),info=core.store.finalCatalogInfo()!
 assert.equal(before.assets.length,98);assert.equal(before.published.length,42);assert.equal(before.drafts.length,42);assert.equal(before.music?.assignments.length,14);assert.equal(before.event.phase,'idle')
 for(const outfit of catalog.outfits){const own=outfitContent(before,outfit.id);assert.equal(own.assets.length,3);assert.equal(own.published.length,3);for(const event of own.published)core.store.validateEvent(event.spec);assert(before.music!.assignments.some(a=>a.outfitId===outfit.id&&info.media.some(m=>m.kind==='dj'&&m.assetId===a.assetId&&m.outfitId===outfit.id)))}
 await ensureBuiltinEvents(core.store,core.eventPackages!,directory);assert.deepEqual(core.snapshot().assets,before.assets);assert.deepEqual(core.snapshot().published,before.published)
 const preview=new BrowserWindow({show:false,width:960,height:540,webPreferences:{sandbox:true,contextIsolation:true,nodeIntegration:false,backgroundThrottling:false}}),decoded=[]
 try{
  await preview.loadURL('data:text/html;charset=utf-8,'+encodeURIComponent('<style>html,body{margin:0;width:100%;height:100%;background:black}video{width:100%;height:100%;object-fit:contain}</style><video muted playsinline preload="auto"></video>'))
  for(const m of info.media){
   const asset=core.store.asset(m.assetId);assert.equal(asset.width,m.width);assert.equal(asset.height,m.height);assert(Math.abs(asset.durationMs!-m.durationMs)<120)
   const result=await preview.webContents.executeJavaScript(`new Promise((resolve,reject)=>{const v=document.querySelector('video'),timer=setTimeout(()=>reject(Error('Final video decode timed out')),20000);v.onloadeddata=()=>{v.onloadeddata=null;v.onseeked=()=>{clearTimeout(timer);resolve({width:v.videoWidth,height:v.videoHeight,duration:v.duration,time:v.currentTime,error:v.error?.message||null})};v.currentTime=Math.max(0,v.duration-.075)};v.onerror=()=>{clearTimeout(timer);reject(Error(v.error?.message||'Final video decode failed'))};v.src=${JSON.stringify(asset.url)};v.load()})`)
   assert.equal(result.error,null);assert.equal(result.width,m.width);assert.equal(result.height,m.height);assert(result.time>result.duration-.2)
   decoded.push({outfit:m.outfitId,kind:m.kind,...result})
   if(['shirt-v1','academy-v1','rabbit-v1'].includes(m.outfitId)&&['idle','dj'].includes(m.kind))writeFileSync(join(data,m.outfitId+'-'+m.kind+'.png'),(await preview.capturePage()).toPNG())
   if(decoded.length%14===0)console.log('Final media first/tail decode: '+decoded.length+'/98')
  }
 }finally{preview.destroy()}
 await main.webContents.executeJavaScript(`document.querySelector('[title="图零零桌面"]')?.click()`)
 const reply=await core.request({type:'desktop.outfit.select',outfitId:'shirt-v1'});assert(reply.ok)
 await new Promise(r=>setTimeout(r,600));await main.webContents.executeJavaScript(`document.querySelector('#wardrobe-panel-tab-content')?.click()`);await new Promise(r=>setTimeout(r,200))
 const layouts=[]
 for(const theme of ['light','dark'])for(const [width,height]of[[1060,720],[1320,900],[1600,1000]]){
  main.setContentSize(width,height);await main.webContents.executeJavaScript(`document.documentElement.dataset.theme='${theme}'`);await new Promise(r=>setTimeout(r,200))
  const view=await main.webContents.executeJavaScript(`({width:innerWidth,height:innerHeight,overflow:document.body.scrollWidth>innerWidth,content:document.querySelector('.character-content')?.innerText||''})`);assert(!view.overflow)
  for(const name of ['沙发小憩','沙发平板','电脑办公'])assert(view.content.includes(name),'Final daily must be visible: '+name)
  writeFileSync(join(data,`final-wardrobe-${theme}-${width}.png`),(await main.capturePage()).toPNG());layouts.push({theme,width,height})
 }
 assert.equal(core.snapshot().event.phase,'idle');assert.deepEqual(core.snapshot().desktop.profiles,before.desktop.profiles)
 writeFileSync(join(data,'builtin-events-result.json'),JSON.stringify({passed:true,media:98,daily:42,events:42,music:14,outfits:14,repeatedStartupStable:true,nativeActionsTested:false,realMediaProbe:true,decoded,layouts},null,2))
}
