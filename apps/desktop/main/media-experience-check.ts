import type { BrowserWindow } from 'electron'
import { randomUUID } from 'node:crypto'
import { writeFileSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'
import type { Asset } from '../../../packages/contracts/index.ts'
import { compileH3Project } from '../../../packages/generation/project.ts'

export async function checkMediaExperience(main: BrowserWindow, core: Application, directory: string) {
  const video = core.store.assets().find(asset => asset.kind === 'video')!
  const js = (code: string) => main.webContents.executeJavaScript(code), wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
  async function click(selector: string) { await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await wait(150) }
  async function key(keyCode: string, modifiers: Electron.KeyboardInputEvent['modifiers'] = []) { main.webContents.sendInputEvent({ type: 'keyDown', keyCode, modifiers }); main.webContents.sendInputEvent({ type: 'keyUp', keyCode, modifiers }); await wait(100) }
  async function capture(name: string) { writeFileSync(join(directory, `${name}.png`), (await main.webContents.capturePage()).toPNG()) }
  const originalBytes = readFileSync(core.store.assetPath(video.id))
  async function derive(operation: 'frame' | 'crop' | 'trim', source: Asset, startMs: number, endMs?: number) {
    const reply = await core.request({ type: 'assets.derive', edit: { id: randomUUID(), assetId: source.id, operation, startMs, ...(endMs ? { endMs } : {}), ...(operation === 'crop' ? { region: { x: .25, y: .25, width: .5, height: .5 } } : {}) } })
    assert.ok(reply.ok, JSON.stringify(reply)); const asset = reply.data as Asset; assert.ok(asset.id); assert.equal(asset.derivation?.assetId, source.id); return asset
  }
  const frame = await derive('frame', video, 800), crop = await derive('crop', frame, 0), trim = await derive('trim', video, 400, 1600)
  assert.equal(frame.width, video.width); assert.equal(crop.width, Math.round(frame.width / 2)); assert.equal(crop.height, Math.round(frame.height / 2))
  assert.ok(Math.abs(trim.durationMs! - 1200) < 250, `Encoded trim duration: ${trim.durationMs}`)
  assert.deepEqual(readFileSync(core.store.assetPath(video.id)), originalBytes, 'Edits must not overwrite original media')
  const assetsBeforeCancel = core.store.assets().length, cancelId = randomUUID()
  const cancelled = core.request({ type: 'assets.derive', edit: { id: cancelId, assetId: video.id, operation: 'trim', startMs: 0, endMs: 2500 } })
  await wait(200); await core.request({ type: 'assets.derive.cancel', id: cancelId })
  assert.deepEqual(await cancelled, { ok: true, data: { cancelled: true } }); assert.equal(core.store.assets().length, assetsBeforeCancel)
  await click('[aria-label="关闭任务中心"]')
  const project = core.store.generationProjects()[0].project, generator = project.nodes.find(node => node.kind === 'h3-generate')!
  const input = compileH3Project(project, generator.id, id => core.store.asset(id)), versionId = randomUUID(), now = new Date().toISOString()
  core.store.saveGenerationJob({ id: versionId, projectId: project.id, nodeId: generator.id, state: 'succeeded', progress: 1, stage: '媒体回归用例，非推理产物', createdAt: now, updatedAt: now, input, package: { id: 'test-fixture', version: '1' }, outputAssetId: trim.id })
  await core.request({ type: 'generation.project.save', project }); await wait(200)
  await click(`[data-id="${generator.id}"] .generation-node`)
  await click('[aria-label="打开素材预览"]')
  assert.equal(await js(`document.querySelectorAll('.version-list>div').length`), 2)
  const framePixels = await js(`(async()=>{const v=document.querySelector('.viewer-monitor video');const read=async time=>{await new Promise(resolve=>{v.addEventListener('seeked',resolve,{once:true});v.currentTime=time});const c=document.createElement('canvas');c.width=32;c.height=18;const ctx=c.getContext('2d');ctx.drawImage(v,0,0,32,18);return [...ctx.getImageData(0,0,32,18).data]};return [await read(.1),await read(.8)]})()`)
  assert.notDeepEqual(framePixels[0], framePixels[1], 'Paused preview seeking changes actual decoded pixels')
  await capture('media-versions-dark')
  await click('.version-list>div:last-child>button:last-child')
  assert.equal(await js(`document.querySelectorAll('.viewer-monitor video').length`), 2)
  await capture('media-compare-dark')
  await key('Delete'); await key('Escape'); await wait(700)
  assert.equal(core.store.generationProjects()[0].project.nodes.length, project.nodes.length, 'Media modal isolates canvas Delete')
  await click('[aria-label="打开素材预览"]')
  await js(`Array.from(document.querySelectorAll('.media-viewer .modal-actions button')).find(e=>e.textContent.includes('恢复这版输入')).click()`); await wait(800)
  const restored = core.store.generationProjects()[0].project
  assert.equal(restored.nodes.find(node => node.id === generator.id && node.kind === 'h3-generate')?.kind, 'h3-generate')
  assert.equal(compileH3Project(restored, generator.id, id => core.store.asset(id)).prompt, input.prompt)
  await click('[aria-label="打开素材预览"]')
  await click('.version-list>div:last-child>button:first-child')
  await js(`Array.from(document.querySelectorAll('.media-viewer .modal-actions button')).find(e=>e.textContent.includes('在节点显示此版')).click()`); await wait(800)
  assert.ok(core.store.generationProjects()[0].project.nodes.find(node => node.id === generator.id)?.resultJobId)
  await click('.reference-add-tools button:first-child')
  const savedCount = core.store.generationProjects()[0].project.nodes.length
  await js(`document.querySelector('[aria-label="搜索参考素材"]').focus()`); await key('A', ['control']); await key('Delete'); await wait(800)
  assert.equal(core.store.generationProjects()[0].project.nodes.length, savedCount, 'Reference picker keyboard cannot delete canvas selection')
  const pickerSize=main.getSize(),pickerLayouts=[]
  for(const theme of ['light','dark'])for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
    main.setSize(width,height)
    await js(`(()=>{const s=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(s,${JSON.stringify(theme)});s.dispatchEvent(new Event('change',{bubbles:true}))})()`)
    await wait(160)
    const geometry=await js(`(()=>{const box=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,width:r.width,height:r.height,bottom:r.bottom,right:r.right}},grid=document.querySelector('.picker-grid');return{dialog:box(document.querySelector('.asset-picker')),grid:{...box(grid),scrollHeight:grid.scrollHeight,clientHeight:grid.clientHeight},footer:box(document.querySelector('.asset-picker .modal-actions')),items:[...grid.querySelectorAll('.picker-item')].slice(0,8).map(e=>({box:box(e),thumb:box(e.querySelector('.picker-thumbnail')),name:box(e.querySelector('strong')),type:box(e.querySelector(':scope>span'))})),viewport:{width:innerWidth,height:innerHeight}}})()`)
    assert(geometry.items.length>=2,'Real material choices exercise card containment')
    for(const item of geometry.items){assert(Math.abs(item.thumb.width/item.thumb.height-16/9)<.05);assert(item.name.y>=item.thumb.bottom);assert(item.type.bottom<=item.box.bottom+1,'Names and type labels must fit inside the card, not overlap subsequent rows')}
    for(const item of geometry.items){const next=geometry.items.find((other:typeof item)=>Math.abs(other.box.x-item.box.x)<1&&other.box.y>item.box.y);if(next)assert(next.box.y>item.box.bottom,'Material rows do not overlap')}
    assert(geometry.grid.clientHeight>0,'The material viewport remains available even with a small fixture catalog')
    assert(geometry.grid.bottom<=geometry.footer.y+1&&geometry.dialog.bottom<=geometry.viewport.height,'Actions remain visible below the grid')
    pickerLayouts.push({theme,width,height,geometry});await capture(`media-picker-${theme}-${width}`)
  }
  await click('.picker-item')
  assert.equal(await js("document.querySelectorAll('.picker-item[aria-pressed=true]').length"),1)
  assert.equal(await js("document.querySelector('.asset-picker .modal-actions .primary').disabled"),false)
  await js(`(()=>{const e=document.querySelector('[aria-label="搜索参考素材"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,'__no_such_material__');e.dispatchEvent(new Event('input',{bubbles:true}))})()`);await wait(100)
  assert.equal(await js("document.querySelectorAll('.picker-item').length"),0)
  assert(await js("document.querySelector('.asset-picker .surface-empty').textContent.includes('没有匹配的素材')"))
  assert.equal(await js("document.querySelector('.asset-picker .modal-actions .primary').disabled"),true)
  main.setSize(pickerSize[0],pickerSize[1])
  await capture('media-reference-picker-dark'); await key('Escape')
  assert.ok(await js(`document.querySelector('[aria-label="视频生成描述"]')`))
  const inputProject = core.store.generationProjects()[0].project, downstreamId = randomUUID()
  inputProject.nodes.push({ id: downstreamId, kind: 'h3-generate', position: {x:900,y:100}, prompt: 'Reference version check', variant: 'ref2va', durationSeconds: 4, aspectRatio: '1:1', seed: 1 })
  inputProject.edges.push({id:randomUUID(),source:generator.id,target:downstreamId})
  await core.request({type:'generation.project.save',project:inputProject})
  const loaded = new Promise<void>(resolve => main.webContents.once('did-finish-load', () => resolve()))
  main.webContents.reload(); await loaded; await wait(500)
  await click('.nav-item[title="AI 创作"]'); await wait(300)
  await click(`[data-id="${downstreamId}"] .generation-node`)
  assert.equal(await js(`document.querySelector('.canvas-reference img').getAttribute('src')`), trim.thumbnail, 'Reference preview uses the latest actual input even when the source displays an old result')
  await capture('media-actual-reference-version-dark')
  writeFileSync(join(directory, 'media-experience.json'), JSON.stringify({ checks: ['decoded frame', 'non destructive crop', 'encoded trim with actual duration', 'cancel cleanup', 'version comparison', 'persisted display version', 'restored input snapshot', 'paused seek changes decoded pixels', 'modal shortcut isolation', 'populated material grid and fixed actions', 'material selection and search empty state'], pickerLayouts, frame, crop, trim }, null, 2))
}
