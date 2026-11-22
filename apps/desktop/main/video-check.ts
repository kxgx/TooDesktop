import {BrowserWindow} from 'electron'
import {checkSelectGeometry} from './select-check.ts'
import {writeFileSync} from 'node:fs'
import {join} from 'node:path'
import {randomUUID} from 'node:crypto'
import assert from 'node:assert/strict'
import type {Application} from '../../../packages/core/application.ts'
import type {OverlayFactory} from '../../../packages/events/coordinator.ts'
import type {EventDraft} from '../../../packages/contracts/index.ts'
const delay=(ms:number)=>new Promise(r=>setTimeout(r,ms))
export async function runVideoCheck(main:BrowserWindow,core:Application,directory:string,overlays:OverlayFactory,duplicate:()=>Promise<void>){
 if(process.env.TOO_VIDEO_CHECK_SCOPE==='surface'){
  await checkSurface(overlays,core.store.assets().find(a=>a.kind==='video')!,directory)
  writeFileSync(join(directory,'video-result.json'),JSON.stringify({checks:['production decoded/held frames remain visible','buffering shows brand loading over the compositor','buffer recovery resumes from the current source position without rewinding','no native input ownership']},null,2));return
 }
 main.setContentSize(1320,900);main.show();main.focus()
 const js=(code:string)=>main.webContents.executeJavaScript(code)
 const click=async(s:string)=>{await js(`document.querySelector(${JSON.stringify(s)}).click()`);await delay(120)}
 const until=async(fn:()=>Promise<boolean>,label:string)=>{const deadline=Date.now()+12000;while(!await fn()){if(Date.now()>deadline)throw Error('Video check timed out: '+label);await delay(50)}}
 const input=async(label:string,value:number)=>{main.focus();main.webContents.focus();await delay(60);await js(`(()=>{const e=document.querySelector('[aria-label="${label}"]');e.focus();e.select()})()`);await main.webContents.insertText(String(value));await until(()=>js(`document.querySelector('[aria-label="${label}"]').value===${JSON.stringify(String(value))}`),'input '+label);await delay(60);await js(`document.querySelector('[aria-label="${label}"]').blur()`);await delay(60)}

 await duplicate();const assets=core.store.assets().filter(a=>a.kind==='video'),[a,b]=assets;assert(b)
 if(process.env.TOO_VIDEO_SURFACE_ONLY==='1'){await checkSurface(overlays,a,directory);writeFileSync(join(directory,'video-result.json'),JSON.stringify({checks:['production first and held frames visibly rendered with and without desktop compositor']}));return}
 const spec:EventDraft={id:randomUUID(),name:'多视频剪辑验收',assetId:a.id,durationMs:2800,videoEditing:{autoJoin:false,tailMs:0,gapFill:'black'},fit:'contain',muted:true,actions:[],videoClips:[{id:randomUUID(),assetId:a.id,atMs:0,inMs:500,durationMs:700},{id:randomUUID(),assetId:b.id,atMs:700,inMs:3000,durationMs:900},{id:randomUUID(),assetId:a.id,atMs:2000,inMs:1000,durationMs:800}]}
 await core.request({type:'draft.save',spec});await click('.nav-item[title="演出编辑器"]');await click(`[data-event-id="${spec.id}"]`)
 await until(()=>js(`document.querySelector('video')?.readyState>=2`),'video decoded')
 assert.equal(await js(`document.querySelectorAll('[data-video-clip]').length`),3)
 await input('播放头位置',1.2);await until(()=>js(`Math.abs(document.querySelector('video').currentTime-3.5)<.05&&!document.querySelector('video').seeking`),'seek into second video')
 await input('播放头位置',.2);await until(()=>js(`Math.abs(document.querySelector('video').currentTime-.7)<.05`),'seek backwards across video boundary')
 await input('播放头位置',1.8);assert.equal(await js(`document.querySelector('video').style.visibility`),'hidden')
 await input('播放头位置',0);await click('[aria-label="播放预览"]');await until(()=>js(`Number(document.querySelector('[aria-label="播放头位置"]').value)>=2.79&&!!document.querySelector('[aria-label="播放预览"]')`),'preview complete across clips and gap')
 await click('.library-tabs button:nth-child(2)');const before=JSON.stringify(core.store.drafts().find(d=>d.spec.id===spec.id)!.spec)
 await click('.editor-media');await click('[aria-label="保存草稿"]');assert.equal(JSON.stringify(core.store.drafts().find(d=>d.spec.id===spec.id)!.spec),before,'Selecting media does not replace the script')
 await click('.media-library-add button');await click('[aria-label="保存草稿"]');assert.equal(core.store.drafts().find(d=>d.spec.id===spec.id)!.spec.videoClips!.length,4)
 await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]');assert.equal(core.store.drafts().find(d=>d.spec.id===spec.id)!.spec.videoClips!.length,3)
 await click(`[data-video-clip="${spec.videoClips![1].id}"]`);await input('源视频入点',2.5);await input('视频片段时长',.6);await click('[aria-label="保存草稿"]')
 assert.equal(core.store.drafts().find(d=>d.spec.id===spec.id)!.spec.videoClips![1].inMs,2500)
 const saved=()=>core.store.drafts().find(d=>d.spec.id===spec.id)!.spec.videoClips!
 const textButton=async(text:string)=>{await js(`Array.from(document.querySelectorAll('.video-clip-actions button')).find(e=>e.textContent.includes(${JSON.stringify(text)})).click()`);await delay(100);await click('[aria-label="保存草稿"]')}
 await textButton('前移一段');assert.equal(saved()[0].id,spec.videoClips![1].id);assert.equal(saved()[0].inMs,2500)
 await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]')
 await click(`[data-video-clip="${spec.videoClips![0].id}"]`);await input('播放头位置',.3);await textButton('在播放头分割');assert.equal(saved().length,4);assert.equal(saved()[1].inMs,800)
 await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]')
 await js(`(()=>{const t=document.querySelector('.sequence-video-track'),r=t.getBoundingClientRect(),d=new DataTransfer();d.setData('application/x-too-video',${JSON.stringify(b.id)});t.dispatchEvent(new DragEvent('drop',{bubbles:true,dataTransfer:d,clientX:r.left+document.querySelector('[data-video-clip]').getBoundingClientRect().width*1.5/.7,clientY:r.top+10}))})()`);await click('[aria-label="保存草稿"]');assert.equal(saved().length,4);assert(saved().some(c=>c.atMs>=1490&&c.atMs<=1510&&c.durationMs>=490))
 await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]')
 const rect=await js(`(()=>{const r=document.querySelector('[data-video-clip="${spec.videoClips![2].id}"]').getBoundingClientRect();return{x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()`)
 main.webContents.sendInputEvent({type:'mouseDown',...rect,button:'left',clickCount:1});main.webContents.sendInputEvent({type:'mouseMove',x:rect.x-40,y:rect.y,modifiers:['leftbuttondown','alt']});await delay(80);main.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});main.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});main.webContents.sendInputEvent({type:'mouseUp',x:rect.x-40,y:rect.y,button:'left',clickCount:1});await click('[aria-label="保存草稿"]');assert.equal(saved()[2].atMs,2000,'Escape cancels the video drag')
 main.webContents.sendInputEvent({type:'mouseDown',...rect,button:'left',clickCount:1});main.webContents.sendInputEvent({type:'mouseMove',x:rect.x-40,y:rect.y,modifiers:['leftbuttondown','alt']});await delay(80);main.webContents.sendInputEvent({type:'mouseUp',x:rect.x-40,y:rect.y,button:'left',clickCount:1});await click('[aria-label="保存草稿"]');assert(saved()[2].atMs<2000&&saved()[2].atMs>1300,'Drag commits video position');await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]');assert.equal(saved()[2].atMs,2000)
 for(const mode of ['light','dark']){await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'${mode}');e.dispatchEvent(new Event('change',{bubbles:true}))})()`);for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){main.setContentSize(width,height);await delay(150);const r=await js(`(()=>{const g=document.querySelector('.editor-media-grid'),w=document.querySelector('.sequence-workspace'),l=document.querySelector('.sequence-library');return {columns:getComputedStyle(g).gridTemplateColumns.split(' ').length,overflow:w.scrollWidth>w.clientWidth,width:l.clientWidth}})()`);assert.equal(r.columns,2);assert(!r.overflow);assert(r.width>=238);writeFileSync(join(directory,`video-editor-${mode}-${width}.png`),(await main.webContents.capturePage()).toPNG())}}
 // Regression for the reported two-video deletion, including preview relocation and stable scale.
 const joined:EventDraft={...spec,id:randomUUID(),name:'自动衔接删除验收',durationMs:2400,videoEditing:{autoJoin:true,tailMs:0,gapFill:'hold'},actions:[],videoClips:[{id:randomUUID(),assetId:a.id,atMs:0,inMs:500,durationMs:1300},{id:randomUUID(),assetId:b.id,atMs:1300,inMs:2000,durationMs:1100}]}
 await core.request({type:'draft.save',spec:joined});await click('.nav-item[title="演出编辑器"]');await click('[data-event-id="'+joined.id+'"]')
 const joinedSaved=()=>core.store.drafts().find(d=>d.spec.id===joined.id)!.spec
 const reset=async()=>{await click('[aria-label="撤销"]');await click('[aria-label="保存草稿"]');assert.equal(joinedSaved().videoClips!.length,2)}
 const visible=async(source:number)=>until(()=>js(`(()=>{const v=document.querySelector('video');if(!v||v.readyState<2||v.seeking||v.style.visibility==='hidden'||Math.abs(v.currentTime-${source})>.07)return false;const c=document.createElement('canvas');c.width=32;c.height=18;c.getContext('2d').drawImage(v,0,0,32,18);return [...c.getContext('2d').getImageData(0,0,32,18).data].some((n,i)=>i%4!==3&&n>30)})()`),'visible decoded frame after edit')
 await input('播放头位置',1.8);await visible(2.5)
 const firstWidth=await js(`document.querySelector('[data-video-clip="${joined.videoClips![0].id}"]').getBoundingClientRect().width`)
 await click('[data-video-clip="'+joined.videoClips![1].id+'"]');await textButton('删除并补齐');assert.equal(joinedSaved().durationMs,1300);await visible(1.76)
 assert(Math.abs(await js(`document.querySelector('[data-video-clip]').getBoundingClientRect().width`)-firstWidth)<1,'delete must not change pixels per second')
 await reset();await click('[data-video-clip="'+joined.videoClips![0].id+'"]');await textButton('删除并补齐');assert.equal(joinedSaved().durationMs,1100);assert.equal(joinedSaved().videoClips![0].atMs,0);await visible(2)
 await reset();await click('[data-video-clip="'+joined.videoClips![1].id+'"]');await textButton('删除并留空');assert.equal(joinedSaved().durationMs,2400);await input('播放头位置',2);await visible(1.76)
 await input('播放头位置',0);await click('[aria-label="播放预览"]');await until(()=>js(`Number(document.querySelector('[aria-label="播放头位置"]').value)>=2.39&&!!document.querySelector('[aria-label="播放预览"]')`),'held tail ends with global clock')
 await reset();await click('[data-video-clip="'+joined.videoClips![1].id+'"]');await textButton('删除并补齐');await click('[data-video-clip]');await textButton('删除并补齐');assert.equal(joinedSaved().videoClips!.length,0);assert(await js(`document.querySelector('.no-preview').textContent.includes('时间线暂无视频')`));assert(await js(`document.querySelector('[aria-label="播放预览"]').disabled`))
 await click('[aria-label="撤销"]');await reset()
 const linkSpec:EventDraft={...joined,id:randomUUID(),name:'关联动作验收',actions:[{id:randomUUID(),kind:'hide-icons',atMs:1500}],actionLinks:[]};linkSpec.actionLinks=[{actionId:linkSpec.actions[0].id,clipId:linkSpec.videoClips![1].id,sourceMs:2200}]
 await core.request({type:'draft.save',spec:linkSpec});await click('.nav-item[title="演出编辑器"]');await click('[data-event-id="'+linkSpec.id+'"]');await click('[data-video-clip="'+linkSpec.videoClips![1].id+'"]');assert.equal(await js(`document.querySelectorAll('.sequence-clip.linked-selection').length`),1)
 await textButton('前移一段');assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.actions[0].atMs,200)
 const selectValue=async(label:string,value:string)=>{await js(`(()=>{const e=document.querySelector('[aria-label="${label}"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(100);await click('[aria-label="保存草稿"]')}
 await click('.sequence-clip');await selectValue('动作时间关联','');assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.actionLinks!.length,0)
 await selectValue('动作时间关联',linkSpec.videoClips![1].id);assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.actionLinks![0].clipId,linkSpec.videoClips![1].id)
 await checkSelectGeometry(main,directory,'joined-action-association')
 await click('[aria-label="演出设置"]');await input('收尾时间',.4);await click('[aria-label="保存草稿"]');assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.durationMs,2800)
 await input('收尾时间',7200);await click('[aria-label="保存草稿"]');assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.durationMs,7202400);assert(await js(`document.querySelectorAll('.sequence-ruler span').length<120`));await js(`document.querySelector('.track-scroll').scrollLeft=document.querySelector('.track-scroll').scrollWidth/2`);await delay(100);assert(await js(`Number(document.querySelector('.sequence-ruler span').textContent)>3000`));await js(`document.querySelector('.track-scroll').scrollLeft=0`);await input('收尾时间',.4);await click('[aria-label="保存草稿"]');
 await selectValue('无视频时的画面','black');assert.equal(core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec.videoEditing?.gapFill,'black');await selectValue('无视频时的画面','hold')
 await click('[data-video-clip="'+linkSpec.videoClips![1].id+'"]');await selectValue('替换当前视频',a.id);const replaced=core.store.drafts().find(d=>d.spec.id===linkSpec.id)!.spec;assert.equal(replaced.videoClips![0].assetId,a.id);assert.equal(replaced.actionLinks![0].sourceMs,200);assert.equal(replaced.actions[0].atMs,200)
 await checkSelectGeometry(main,directory,'joined-video-replacement')
 for(const mode of ['light','dark'])for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){main.setContentSize(width,height);await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,'${mode}');e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await delay(150);assert(await js(`(()=>{const h=document.querySelector('.sequence-timeline-heading'),w=document.querySelector('.sequence-workspace');return h.scrollWidth<=h.clientWidth&&w.scrollWidth<=w.clientWidth})()`));writeFileSync(join(directory,`joined-editor-${mode}-${width}.png`),(await main.webContents.capturePage()).toPNG())}
 // Production overlay adapter/renderer, hidden and unattached: no desktop actions or OS input.
 const times:number[]=[],errors:string[]=[],prior=new Set(BrowserWindow.getAllWindows().map(w=>w.id));let ended=false
 const overlay=await overlays.prepare(spec,a,{progress:ms=>times.push(ms),ended:()=>{ended=true},error:e=>errors.push(e)},new AbortController().signal,undefined,assets)
 try{overlay.play();await until(async()=>ended||errors.length>0,'formal media sequence');assert.deepEqual(errors,[]);assert(times.length>15);assert(times.every((ms,i)=>!i||ms>=times[i-1]));assert(times.some(ms=>ms>700&&ms<1600));assert(times.some(ms=>ms>2000));const surface=BrowserWindow.getAllWindows().find(w=>!prior.has(w.id));assert(surface);assert(await surface.webContents.executeJavaScript(`document.querySelector('video').currentTime>=1.7`))}finally{overlay.close()}
 const held:EventDraft={...joined,videoClips:[joined.videoClips![0]],videoEditing:{autoJoin:true,tailMs:1100,gapFill:'hold'}}
 let heldEnded=false;const heldTimes:number[]=[],heldErrors:string[]=[]
 const heldOverlay=await overlays.prepare(held,a,{progress:ms=>heldTimes.push(ms),ended:()=>{heldEnded=true},error:e=>heldErrors.push(e)},new AbortController().signal,undefined,assets)
 try{heldOverlay.play();await until(async()=>heldEnded||heldErrors.length>0,'formal held-frame tail');assert.deepEqual(heldErrors,[]);assert(heldTimes.some(t=>t>1800));assert(heldTimes.every((t,i)=>!i||t>=heldTimes[i-1]))}finally{heldOverlay.close()}
 await checkSurface(overlays,a,directory)
 assert.equal(core.events.state.phase,'idle')
 writeFileSync(join(directory,'video-result.json'),JSON.stringify({checks:['two-hour tail saves without clamping; bounded ruler ticks','two videos delete first/last relocates to actual nonblack frame','delete leaves no accidental tail','deletion preserves pixels per second','explicit leave-gap holds frame with continuous clock','empty timeline cannot play stale video','linked action follows reorder; UI unlink/relink, replace and tail settings; open selects; six layouts','source-in seeks across clips','backward seek','gap preview','continuous preview completion','single click does not replace','append plus undo','trim persistence','reorder and split preserve source in points','drop into video gap','video pointer drag commits once and Escape cancels','two-column media and fixed geometry in light/dark','production overlay media clock monotonic across cuts and gaps; no OS input'],times},null,2))
}

async function checkSurface(overlays:OverlayFactory,asset:import('../../../packages/contracts/index.ts').Asset,directory:string){
 const wait=async(fn:()=>boolean)=>{const end=Date.now()+8000;while(!fn()){assert(Date.now()<end,'Production frame timeout');await delay(30)}}
 const spec:EventDraft={id:randomUUID(),name:'正式画面层级验证',assetId:asset.id,durationMs:1500,fit:'cover',muted:true,actions:[],videoClips:[{id:randomUUID(),assetId:asset.id,atMs:0,inMs:500,durationMs:700}],videoEditing:{autoJoin:true,tailMs:800,gapFill:'hold'}}
 for(const compositing of [false,true]){
  const prior=new Set(BrowserWindow.getAllWindows().map(w=>w.id));let ended=false;const errors:string[]=[];
  const desktop=compositing?{bounds:{x:0,y:0,width:1280,height:720},primary:{x:0,y:0,width:1280,height:720},displays:[],icons:[],iconsVisible:true}:undefined;
  const overlay=await overlays.prepare(spec,asset,{progress(){},ended(){ended=true},error(e){errors.push(e)}},new AbortController().signal,desktop,[asset]);
  try{
   const surface=BrowserWindow.getAllWindows().find(w=>!prior.has(w.id));assert(surface);surface.setBounds({x:80,y:80,width:640,height:360});surface.showInactive();
   if(!compositing){
    overlay.play()
    const until=async(code:string)=>{const end=Date.now()+8000;while(!await surface.webContents.executeJavaScript(code)){assert(Date.now()<end,'Video loading check timeout');await delay(20)}}
    await until("document.querySelector('video').currentTime>.64")
    const source=await surface.webContents.executeJavaScript("(()=>{const v=document.querySelector('video');v.pause();v.dispatchEvent(new Event('waiting'));return v.currentTime})()")
    await until("!!document.querySelector('.desktop-loading')")
    writeFileSync(join(directory,'formal-video-buffer-loading.png'),(await surface.webContents.capturePage()).toPNG())
    await delay(80)
    assert(Math.abs(await surface.webContents.executeJavaScript("document.querySelector('video').currentTime")-source)<.035,'A buffering frame stays at its current source position')
    await surface.webContents.executeJavaScript("document.querySelector('video').dispatchEvent(new Event('canplay'))")
    await until("!document.querySelector('.desktop-loading')")
    assert(await surface.webContents.executeJavaScript("document.querySelector('video').currentTime")>=source-.035,'Buffer recovery never rewinds to the clip in-point')
   }
   if(process.env.TOO_VIDEO_SURFACE_BASELINE==='1')await surface.webContents.insertCSS('.media-surface .surface-video{position:static!important;inset:auto!important}.sequence-video-backdrop{z-index:auto!important}');
   for(const stage of ['first','held']){
    if(stage==='held'){overlay.play();await wait(()=>ended||errors.length>0);assert.deepEqual(errors,[])}
    await delay(200);const info=await surface.webContents.executeJavaScript(`(()=>{const v=document.querySelector('video'),style=getComputedStyle(v),r=v.getBoundingClientRect(),c=document.createElement('canvas');c.width=32;c.height=18;c.getContext('2d').drawImage(v,0,0,32,18);return{style:{position:style.position,zIndex:style.zIndex,visibility:style.visibility},rect:{x:r.x,y:r.y,width:r.width,height:r.height},ready:v.readyState,time:v.currentTime,lit:[...c.getContext('2d').getImageData(0,0,32,18).data].filter((n,i)=>i%4!==3&&n>30).length,stack:document.elementsFromPoint(innerWidth/2,innerHeight/2).map(e=>e.className)}})()`);writeFileSync(join(directory,'formal-layout-'+compositing+'-'+stage+'.json'),JSON.stringify(info,null,2));const shot=await surface.webContents.capturePage();const label='formal-'+(compositing?'compositor':'video-only')+'-'+stage;writeFileSync(join(directory,label+'.png'),shot.toPNG());
    const bitmap=shot.toBitmap(),{width,height}=shot.getSize();let lit=0;
    for(let y=Math.floor(height*.4);y<height*.6;y++)for(let x=Math.floor(width*.4);x<width*.6;x++){const i=(y*width+x)*4;if(Math.max(bitmap[i],bitmap[i+1],bitmap[i+2])>30)lit++}
    assert(lit>width*height*.005,'Production surface center is black: '+label)
   }
  }finally{overlay.close()}
 }
}
