import type { BrowserWindow } from 'electron'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'
import type { Asset, FallAction, GenerationProject } from '../../../packages/contracts/index.ts'
import { createAction, motionPresets } from '../../../packages/events/animation.ts'

/** Visual comparison fixture only: separate data directory, supplied local media, no inference. */
export async function runStudioReview(main: BrowserWindow, core: Application, directory: string, media: Asset[]) {
  const video = media.find(asset => asset.kind === 'video'), image = media.find(asset => asset.kind === 'image')
  assert.ok(video && image, 'Studio review requires an explicitly supplied video and image')
  const action = createAction('icons-fall', 800) as FallAction
  Object.assign(action, { region: {x:0,y:0,width:.3,height:1}, motion: structuredClone(motionPresets.explode.motion), strength:1, staggerMs:0, settleAtBottom:true, style:'tumble', order:'center-out', durationMs:2400 })
  const desktopReply = await core.request({type:'desktop.layout'})
  if (desktopReply.ok) {
    const { bounds:b, primary:p } = desktopReply.data as import('../../../packages/contracts/index.ts').DesktopLayout
    action.region={x:(p.x-b.x)/b.width,y:(p.y-b.y)/b.height,width:p.width*.3/b.width,height:p.height/b.height}
  }
  const draft = { id:randomUUID(), name:'午后 · 桌面清场', assetId:video.id, durationMs:Math.min(8000,video.durationMs!), actions:[createAction('show-desktop',0),action], fit:'cover' as const, muted:true }
  core.store.publish(draft)
  if (process.env.TOO_EDITOR_REVIEW_ONLY === '1') {
    const second={...structuredClone(action),id:randomUUID(),atMs:2400}
    const owned=createAction('window-open',500)
    const moving={...createAction('window-move',1600),bounds:{x:.5,y:.2,width:.4,height:.5}}
    const fixture={...draft,actions:[...draft.actions,second,owned,moving]}
    const published=await core.request({type:'event.publish',spec:fixture});assert.ok(published.ok)
    const revision=published.data as import('../../../packages/contracts/index.ts').PublishedEvent
    const wait=(ms:number)=>new Promise(resolve=>setTimeout(resolve,ms)), js=(code:string)=>main.webContents.executeJavaScript(code)
    await js("window.too.request({type:'snapshot'})")
    main.show(); main.focus(); await wait(300)
    await js("document.querySelector('.nav-item[title=\"演出编辑器\"]').click()");await wait(160)
    await js("document.querySelector('[title=\"作品与草稿\"]').click()");await wait(160)
    await js("[...document.querySelectorAll('.event-cover')].find(b=>b.getAttribute('aria-label')==='编辑 午后 · 桌面清场').click()");await wait(400)
    for(const mode of ['light','dark']) {
      await js("(()=>{const e=document.querySelector('[aria-label=\"界面主题\"]');e.value='"+mode+"';e.dispatchEvent(new Event('change',{bubbles:true}))})()")
      for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {
        main.setContentSize(width,height);await wait(180)
        await js("(()=>{const e=document.querySelector('[aria-label=\"播放头位置\"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'2.1');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}))})()")
        await js('document.fonts.ready.then(()=>true)');await wait(250)
        writeFileSync(join(directory,'editor-media-'+mode+'-'+width+'.png'),(await main.webContents.capturePage()).toPNG())
      }
    }
    writeFileSync(join(directory,'studio-review.json'),JSON.stringify({purpose:'Editor v2 visual review with supplied local video, two overlapping physics clips and an Explorer motion; simulated preview only.',revisionId:revision.revisionId},null,2))
    return
  }
  const ref=randomUUID(), prompt=randomUUID(), first=randomUUID(), next=randomUUID()
  const project: GenerationProject = {id:randomUUID(),name:'午后桌面',viewport:{x:0,y:62,zoom:1},nodes:[
    {id:ref,kind:'image-reference',assetId:image.id,position:{x:205,y:34}},
    {id:prompt,kind:'prompt',text:'女孩起身，轻轻挥手。桌面图标像被推开一样，向两侧散落。',position:{x:205,y:250}},
    {id:first,kind:'h3-generate',variant:'fl2va',prompt:'固定镜头，女孩起身看向镜头，轻轻挥手。自然的午后光线。',durationSeconds:6,aspectRatio:'16:9',seed:41,position:{x:510,y:18}},
    {id:next,kind:'h3-generate',variant:'ref2va',prompt:'保持人物与镜头一致，让动作更加轻盈。',durationSeconds:6,aspectRatio:'16:9',seed:42,position:{x:826,y:44}}
  ],edges:[{id:randomUUID(),source:ref,target:first,role:'first-frame'},{id:randomUUID(),source:prompt,target:first},{id:randomUUID(),source:first,target:next}]}
  // Bind known local videos to test result rendering. These are not model outputs.
  for (const nodeId of [first,next]) { const now=new Date().toISOString(); core.store.saveGenerationJob({id:randomUUID(),projectId:project.id,nodeId,state:'succeeded',progress:1,stage:'界面对照素材（非模型生成）',createdAt:now,updatedAt:now,outputAssetId:video.id}) }
  await core.request({type:'generation.project.save',project})
  const wait=(ms:number)=>new Promise(resolve=>setTimeout(resolve,ms)), js=(code:string)=>main.webContents.executeJavaScript(code)
  async function click(selector:string) { await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await wait(160) }
  async function theme(value:string) { await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}))})()`); await wait(120) }
  async function capture(name:string) { await js(`document.fonts.ready.then(()=>true)`); await wait(200); writeFileSync(join(directory,`${name}.png`),(await main.webContents.capturePage()).toPNG()) }
  main.setContentSize(1288,725); main.show(); main.focus()
  await wait(300)
  const geometry=[]
  for (const mode of ['light','dark']) {
    await theme(mode)
    await click('.nav-item[title="我的壁纸"]')
    await click(`.asset-image[aria-label=${JSON.stringify(`选择 ${video.name}`)}]`)
    await capture(`studio-wallpaper-${mode}`)
    await click('.nav-item[title="演出编辑器"]'); await click('[title="作品与草稿"]')
    await click(`.event-cover[aria-label="编辑 午后 · 桌面清场"]`)
    await js(`(()=>{const e=document.querySelector('[aria-label="预览范围"]');e.value='primary';e.dispatchEvent(new Event('change',{bubbles:true}))})()`); await wait(180)
    await js(`(()=>{const e=document.querySelector('[aria-label="播放头位置"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'2.6');e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
    await capture(`studio-editor-${mode}`)
    await click('.nav-item[title="AI 创作"]')
    await capture(`studio-canvas-${mode}`)
    geometry.push(await js(`(()=>{const r=s=>document.querySelector(s).getBoundingClientRect().toJSON();return {theme:document.documentElement.dataset.theme,width:innerWidth,height:innerHeight,fontLoaded:document.fonts.check('12px "TooDesktop Sans"'),header:r('.appbar'),appearance:r('.appearance-control'),stage:r('.generation-stage'),composer:r('.canvas-composer'),handles:[...document.querySelectorAll('.react-flow__handle')].map(e=>({type:e.dataset.handlepos,rect:e.getBoundingClientRect().toJSON()})),edges:[...document.querySelectorAll('.react-flow__edge-path')].map(e=>({d:e.getAttribute('d'),start:((p)=>({x:p.x,y:p.y}))(e.getPointAtLength(0).matrixTransform(e.getScreenCTM())),end:((p)=>({x:p.x,y:p.y}))(e.getPointAtLength(e.getTotalLength()).matrixTransform(e.getScreenCTM()))}))}})()`))
    await click('[aria-label="高级生成设置"]'); await capture(`studio-parameters-${mode}`); await click('[aria-label="关闭高级生成设置"]')
    await click('.reference-add-tools button:first-child'); await capture(`studio-reference-picker-${mode}`)
    await click('.asset-picker .modal-heading .icon-button')
    await click('[aria-label="打开素材预览"]'); await wait(1000); await capture(`studio-media-preview-${mode}`)
    await js(`Array.from(document.querySelectorAll('.viewer-tools button')).find(button=>button.textContent.includes('裁切时长')).click()`); await wait(100); await capture(`studio-media-trim-${mode}`)
    await click('[aria-label="关闭素材预览"]')
  }
  for (const row of geometry) {
    assert.ok(row.fontLoaded && row.appearance.width === 28)
    for (const edge of row.edges) for (const [point,type] of [[edge.start,'right'],[edge.end,'left']] as const) assert.ok(row.handles.some((handle: {type:string;rect:{x:number;y:number;width:number;height:number}}) => handle.type === type && Math.hypot(point.x-handle.rect.x-handle.rect.width/2,point.y-handle.rect.y-handle.rect.height/2)<1), 'Reference wires meet visible port centers')
  }
  const audioFixture = media.find(asset => asset.name === '验证有声.mp4')
  let audioEvidence: { sourceTracks: number; outputTracks: number; durationMs: number | null } | undefined
  if (audioFixture) {
    const audioTracks = (asset: Asset) => js(`(async()=>{const v=document.createElement('video');v.crossOrigin='anonymous';v.muted=true;const loaded=new Promise((resolve,reject)=>{v.onloadeddata=resolve;v.onerror=()=>reject(new Error('Audio fixture decode failed'))});v.src=${JSON.stringify(asset.url)};await loaded;await v.play();const stream=v.captureStream(),count=stream.getAudioTracks().length;stream.getTracks().forEach(track=>track.stop());v.pause();v.removeAttribute('src');v.load();return count})()`)
    const sourceTracks = await audioTracks(audioFixture)
    assert.ok(sourceTracks > 0, 'The supplied audio fixture must contain an audio track')
    const reply = await core.request({ type: 'assets.derive', edit: { id: randomUUID(), assetId: audioFixture.id, operation: 'trim', startMs: 500, endMs: 2000 } })
    assert.ok(reply.ok, JSON.stringify(reply)); const output = reply.data as Asset
    const outputTracks = await audioTracks(output)
    assert.equal(outputTracks, sourceTracks, 'The local encoder must preserve the audio track')
    audioEvidence = { sourceTracks, outputTracks, durationMs: output.durationMs }
  }
  writeFileSync(join(directory,'studio-review.json'),JSON.stringify({purpose:'Actual renderer using supplied local media, at the approved v6 preview content size. No H3 inference.',geometry,audioEvidence},null,2))
}
