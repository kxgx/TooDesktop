import { BrowserWindow, nativeTheme } from 'electron'
import { readFileSync, writeFileSync } from 'node:fs'
import { checkSelectGeometry } from './select-check.ts'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import type { Application } from '../../../packages/core/application.ts'
import { checkCanvasStability } from './canvas-stability-check.ts'
import { checkMediaExperience } from './media-experience-check.ts'
import { checkBatchConnections } from './batch-connections-check.ts'
import { createGenerationProject } from '../../../packages/generation/project.ts'
import { runGenerationAttentionCheck } from './generation-attention-check.ts'

const delay = (milliseconds: number) => new Promise(resolve => setTimeout(resolve, milliseconds))

// Disposable store, real renderer input. No model execution or user desktop input suppression.
export async function runGenerationCheck(main: BrowserWindow, core: Application, directory: string) {
  main.setSize(1320, 900); main.show(); main.focus(); main.webContents.focus()
  const js = async (code: string) => {
    try { return await main.webContents.executeJavaScript(code) }
    catch (error) { writeFileSync(join(directory, 'generation-failure.png'), (await main.webContents.capturePage()).toPNG()); throw new Error(`Renderer check failed: ${code}`, { cause: error }) }
  }
  async function click(selector: string) { await js(`(()=>{const element=document.querySelector(${JSON.stringify(selector)});if(!element)throw new Error('Missing '+${JSON.stringify(selector)});element.focus();element.click()})()`); await delay(150) }
  async function value(label: string, value: string, type = 'HTMLSelectElement') { await js(`(()=>{const element=document.querySelector('[aria-label="${label}"]');element.focus();Object.getOwnPropertyDescriptor(${type}.prototype,'value').set.call(element,${JSON.stringify(value)});element.dispatchEvent(new Event('input',{bubbles:true}));element.dispatchEvent(new Event('change',{bubbles:true}))})()`); await delay(150) }
  async function capture(name: string) { await js('document.fonts.ready.then(()=>true)'); await delay(160); writeFileSync(join(directory, `${name}.png`), (await main.webContents.capturePage()).toPNG()) }
  const rect = (selector: string) => js(`(()=>{const r=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()`)
  async function pointerDrag(from: { x: number; y: number }, to: { x: number; y: number }) {
    main.webContents.sendInputEvent({ type: 'mouseMove', ...from }); main.webContents.sendInputEvent({ type: 'mouseDown', button: 'left', clickCount: 1, ...from }); await delay(70)
    for (let step = 1; step <= 6; step++) { main.webContents.sendInputEvent({ type: 'mouseMove', button: 'left', modifiers: ['leftbuttondown'], x: Math.round(from.x + (to.x - from.x) * step / 6), y: Math.round(from.y + (to.y - from.y) * step / 6) }); await delay(25) }
    main.webContents.sendInputEvent({ type: 'mouseUp', button: 'left', clickCount: 1, ...to }); await delay(200)
  }
  async function key(keyCode: string) {
    main.webContents.sendInputEvent({ type: 'keyDown', keyCode })
    if (keyCode === 'Enter' || keyCode === 'Space') main.webContents.sendInputEvent({ type: 'char', keyCode: keyCode === 'Enter' ? '\r' : ' ' })
    main.webContents.sendInputEvent({ type: 'keyUp', keyCode }); await delay(120)
  }
  const layout = () => js(`(()=>{const rect=s=>{const r=document.querySelector(s).getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height}};return {header:rect('.appbar'),sidebar:rect('.studio-sidebar'),footer:rect('.app-footer'),stage:rect('.generation-stage')}})()`)
  await click('.nav-item[title="AI 创作"]')
  assert.equal(await js(`document.querySelectorAll('.generation-node').length`), 3)
  assert.equal(await js(`!!document.querySelector('.canvas-inspector,.canvas-project-heading,.canvas-top-tools')`),false)
  assert.equal(await js(`document.querySelector('.generation-node-h3-generate').textContent.includes('最新结果')`),false,'Empty results must not claim a latest output')
  assert.deepEqual(await js(`Array.from(document.querySelectorAll('#workspace-actions button')).map(b=>b.getAttribute('aria-label'))`),['打开 AI 创作在线版'],'Canvas header contains the explicit online entry, without duplicated local result actions')
  const stable = await layout()
  await click('[aria-label="配置本地生成"]')
  assert.equal(await js(`document.querySelector('.generation-runtime strong').textContent`), '尚未安装本地生成组件')
  assert.equal(await js(`document.querySelectorAll('.setup-profiles>div').length`), 2)
  assert.equal(await js(`Array.from(document.querySelectorAll('.setup-profiles button')).every(button=>button.disabled)`), true)
  await click('.setup-license input')
  assert.equal(await js(`Array.from(document.querySelectorAll('.setup-profiles button')).every(button=>!button.disabled)`), true)
  assert.ok(await js(`document.querySelector('.health-panel').textContent.includes('Qwen3.8')`),'Shared local model is discoverable in model settings')
  for(const mode of ['light','dark']) {
    await value('界面主题',mode)
    for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]) { main.setSize(width,height); await capture(`local-ai-settings-${mode}-${width}`) }
  }
  main.setSize(1320,900); await value('界面主题','light')
  await click('[aria-label="关闭运行状态"]')
  await click('.generation-node-prompt')
  await value('文字输入内容', '白发猫耳女孩坐在窗边，镜头缓慢推进，窗外有轻微雨声', 'HTMLTextAreaElement')
  assert.deepEqual(await layout(), stable)
  const beforeDrag = await rect('.generation-node-prompt>header')
  main.focus(); main.webContents.focus()
  await capture('generation-before-drag')
  const dragHit = await js(`document.elementFromPoint(${beforeDrag.x},${beforeDrag.y})?.outerHTML`)
  await pointerDrag(beforeDrag, { x: beforeDrag.x + 25, y: beforeDrag.y + 95 })
  const afterDrag = await rect('.generation-node-prompt>header')
  assert.ok(afterDrag.y - beforeDrag.y > 60 && afterDrag.x - beforeDrag.x > 10, `A real pointer drag moves the node: ${JSON.stringify({ beforeDrag, afterDrag, dragHit })}`)
  await click('[aria-label="撤销画布操作"]')
  assert.deepEqual(await rect('.generation-node-prompt>header'), beforeDrag)
  await click('.generation-node-h3-generate')
  await value('视频生成描述', '自然光，安静的日常镜头', 'HTMLTextAreaElement')
  await click('.generation-project-list button.active')
  assert.equal(await js(`document.querySelector('[aria-label="视频生成描述"]').value`), '自然光，安静的日常镜头', 'Clicking the current project cannot restore a stale saved copy')
  await click('[aria-label="断开文字输入的引用"]')
  assert.equal(await js(`document.querySelectorAll('.canvas-reference').length`), 0)
  await pointerDrag(await rect('.generation-node-prompt .react-flow__handle.source'), await rect('.generation-node-h3-generate .react-flow__handle.target'))
  assert.equal(await js(`document.querySelectorAll('.canvas-composer .canvas-reference').length`), 1, 'Dragging a wire creates the real input reference')
  assert.deepEqual(await layout(), stable)
  assert.equal(await js(`document.querySelectorAll('.generation-options select').length`), 3, 'Model, ratio and resolution are directly selectable')
  assert.equal(await js(`document.querySelector('[aria-label="生成模型"]').value`), 'minimax-h3')
  assert.deepEqual(await js(`Array.from(document.querySelector('[aria-label="生成能力"]').options).map(option=>option.value)`), ['ref2va','fl2va'])
  main.focus(); main.webContents.focus()
  await js(`document.querySelector('[aria-label="视频时长"]').focus()`); await key('Right')
  assert.equal(await js(`document.querySelector('[aria-label="视频时长"]').value`), '7', 'Duration slider accepts one-second keyboard steps')
  await value('视频时长', '6', 'HTMLInputElement')
  const slider = await js(`(()=>{const r=document.querySelector('[aria-label="视频时长"]').getBoundingClientRect();return {left:Math.round(r.left+5),right:Math.round(r.right-5),y:Math.round(r.y+r.height/2)}})()`)
  await pointerDrag({x:slider.left,y:slider.y}, {x:slider.right,y:slider.y})
  assert.equal(await js(`document.querySelector('[aria-label="视频时长"]').value`), '15', 'Duration can be dragged to maximum')
  await value('视频时长', '6', 'HTMLInputElement')
  await js(`document.querySelector('[aria-label="视频比例"]').focus()`); await key('Enter')
  assert.ok(await js(`document.querySelector('[aria-label="视频比例"]').matches(':open')`))
  await capture('generation-select-open'); await key('Escape')
  await value('生成能力', 'ref2va')
  await value('视频分辨率', '512p')
  await value('视频比例', '9:16')
  await key('Escape')
  await click('[aria-label="保存画布"]'); await delay(150)
  let record = core.store.generationProjects()[0]
  assert.ok(record.project.nodes.some(node => node.kind === 'prompt' && node.text.includes('白发猫耳女孩')))
  const generator = record.project.nodes.find(node => node.kind === 'h3-generate')!, generated = core.store.assets().find(asset => asset.kind === 'video')!
  assert.ok(generator && generated)
  assert.equal(generator.resolution, '512p'); assert.equal(generator.aspectRatio, '9:16'); assert.equal(generator.variant, 'ref2va')
  const completedAt = new Date().toISOString()
  // Fixture tests binding an existing decoded video; it is not a claim of H3 inference.
  core.store.saveGenerationJob({ id: randomUUID(), projectId: record.project.id, nodeId: generator.id, state: 'succeeded', progress: 1, stage: '已加入素材库', createdAt: completedAt, updatedAt: completedAt, outputAssetId: generated.id })
  await core.request({ type: 'generation.project.save', project: record.project }); await delay(200)
  assert.ok(await js(`!!document.querySelector('.generation-node-output img') && !!document.querySelector('.generation-node-h3-generate img')`))
  await checkCanvasStability(main, directory)
  await click('.canvas-node-tools button:first-child')
  await click('[aria-label="保存画布"]'); await delay(150)
  record = core.store.generationProjects()[0]
  assert.equal(record.project.nodes.length, 4)
  assert.equal(record.project.edges.length, 3)
  const duplicate = record.project.nodes.find(node => node.kind === 'h3-generate' && node.id !== generator.id)!
  assert.ok(duplicate && duplicate.kind === 'h3-generate' && duplicate.prompt?.includes('自然光'))
  await value('视频生成描述', '另一个镜头', 'HTMLTextAreaElement')
  await click('[aria-label="保存画布"]'); await delay(150)
  assert.ok(core.store.generationProjects()[0].project.nodes.some(node => node.id === generator.id && node.kind === 'h3-generate' && node.prompt?.includes('自然光')))
  await click('[aria-label="删除所选节点"]')
  await click('[aria-label="撤销画布操作"]')
  await click('[aria-label="保存画布"]'); await delay(150)
  assert.equal(core.store.generationProjects()[0].project.nodes.length, 4)
  // Node selection and page switching do not reframe or discard the canvas.
  const viewportBefore = await js(`document.querySelector('.react-flow__viewport').style.transform`)
  await click('.nav-item[title="我的壁纸"]'); await click('.nav-item[title="AI 创作"]')
  assert.equal(await js(`document.querySelector('.react-flow__viewport').style.transform`), viewportBefore)
  await click(`[data-id="${duplicate.id}"] .generation-node`)
  await click('[aria-label="删除所选节点"]'); await click('[aria-label="保存画布"]'); await delay(150)
  await new Promise<void>(resolve => { main.webContents.once('did-finish-load', () => resolve()); main.reload() })
  for (let i = 0; i < 40 && !await js(`!!document.querySelector('.nav-item')`); i++) await delay(100)
  await click('.nav-item[title="AI 创作"]')
  assert.ok(await js(`document.querySelector('[aria-label="视频生成描述"]').value.includes('自然光')`))
  assert.equal(await js(`document.querySelectorAll('.generation-node').length`), 3)
  assert.equal(await js(`document.querySelector('[aria-label="视频分辨率"]').value`), '512p', 'Resolution survives save/reload')
  const geometries = []
  for (const mode of ['light', 'dark']) {
    await value('界面主题', mode)
    for (const [width, height] of [[1060, 720], [1320, 900], [1600, 1000]]) {
      main.setSize(width, height); await delay(200)
      const geometry = await js(`(()=>{const root=document.documentElement,rect=s=>{const r=document.querySelector(s).getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height,right:r.right,bottom:r.bottom}};return {width:innerWidth,height:innerHeight,scrollWidth:root.scrollWidth,scrollHeight:root.scrollHeight,stage:rect('.generation-stage'),composer:rect('.canvas-composer')}})()`)
      assert.ok(geometry.scrollWidth <= geometry.width && geometry.scrollHeight <= geometry.height)
      assert.ok(geometry.stage.width > 400 && geometry.stage.height > 400)
      assert.ok(geometry.composer.x >= geometry.stage.x && geometry.composer.right <= geometry.width && geometry.composer.bottom < geometry.stage.bottom - 40)
      geometries.push({ mode, width, height, geometry }); await capture(`generation-${mode}-${width}`)
      await checkSelectGeometry(main, directory, `generation-controls-${mode}-${width}`)
      if (width === 1320) { await js(`document.querySelector('[aria-label="视频分辨率"]').focus()`); await key('Enter'); await capture(`generation-picker-${mode}`); await key('Escape'); await click('[aria-label="高级生成设置"]'); assert.equal(await js(`document.querySelectorAll('.parameter-modal select').length`), 0, 'Common selectors are not hidden inside advanced settings'); await capture(`generation-advanced-${mode}`); await key('Escape') }
    }
  }
  // Dragging a port into empty canvas offers an attached downstream generation.
  const port = await rect('.generation-node-h3-generate .react-flow__handle.source')
  await pointerDrag(port, { x: port.x + 270, y: port.y + 310 })
  assert.ok(await js(`document.querySelector('.canvas-add-menu').textContent.includes('连接到新节点')`))
  await click('.canvas-add-menu>button'); await click('[aria-label="保存画布"]'); await delay(150)
  assert.equal(core.store.generationProjects()[0].project.nodes.length, 4)
  assert.equal(core.store.generationProjects()[0].project.edges.length, 3)
  await click('.studio-sidebar-bottom button:first-child')
  assert.ok(await js(`document.querySelector('.studio-drawer').textContent.includes('做成演出')`))
  await capture('generation-tasks')
  await key('Delete'); await delay(750)
  assert.equal(core.store.generationProjects()[0].project.nodes.length, 4, 'Task dialog cannot delete a selected canvas node behind it')
  await js(`console.error('ResizeObserver loop completed with undelivered notifications.');console.error('ResizeObserver loop completed with undelivered notifications.')`)
  await delay(100)
  const entries = readFileSync(join(directory, 'logs', 'too-desktop.log'), 'utf8').trim().split('\n').map(line => JSON.parse(line))
  assert.equal(entries.filter(entry => entry.message === 'Chromium 尺寸观察通知已去重').length, 1)
  assert.equal(entries.some(entry => entry.level === 'error' && String(entry.message).startsWith('ResizeObserver loop')), false)
  await checkMediaExperience(main, core, directory)
  await click('[aria-label="新建 AI 创作项目"]')
  await click('[aria-label="添加节点"]')
  assert.deepEqual(await js(`Array.from(document.querySelectorAll('.canvas-add-menu>button')).map(button=>button.textContent)`), ['视频生成','文字输入','图片','视频','音频'])
  await click('.canvas-add-menu>button:nth-of-type(3)')
  await click('.reference-composer header button')
  await click('.picker-item'); await click('.asset-picker .modal-actions .primary')
  assert.equal(await js(`document.querySelector('.reference-composer').textContent.includes('默认用途') || !!document.querySelector('.reference-composer select')`), false)
  for (const theme of ['light','dark']) { await value('界面主题', theme); await capture(`generation-material-${theme}`) }
  await pointerDrag(await rect('.generation-node-image-reference .react-flow__handle.source'), await rect('.generation-node-h3-generate .react-flow__handle.target'))
  assert.equal(await js(`document.querySelector('[aria-label="输入位置"]').value`), 'first-frame', 'A plain image fills the receiving first frame slot')
  await click('[aria-label="保存画布"]'); await delay(200)
  const materialProject = core.store.generationProjects()[0].project, imageNode = materialProject.nodes.find(node=>node.kind==='image-reference')!
  assert.ok(imageNode && !('role' in imageNode), 'Saved materials have no input purpose')
  assert.equal(materialProject.edges.find(edge=>edge.source===imageNode.id)?.role, 'first-frame', 'Input purpose is persisted on the connection')
  await capture('generation-frame-input-dark')
  await value('生成能力', 'ref2va')
  assert.ok(await js(`Array.from(document.querySelectorAll('.canvas-reference>button:first-child>span')).some(element=>element.textContent==='图片 1')`), 'Full reference inputs expose the actual image index')
  assert.ok(await js(`document.querySelector('[aria-label="视频生成描述"]').placeholder.includes('自动作为参考')`))
  for (const theme of ['light','dark']) { await value('界面主题', theme); await capture(`generation-reference-labels-${theme}`) }
  try { await checkBatchConnections(main,core,directory) }
  catch (error) { await capture('batch-failure'); throw error }
  const mixed = createGenerationProject('引用布局验收'), media = core.store.assets()
  const mixedGenerator = mixed.nodes.find(node => node.kind === 'h3-generate')!
  mixedGenerator.variant = 'ref2va'; mixedGenerator.prompt = '保留图片1的色彩，参考视频1的运动，让画面缓慢变化。'; mixedGenerator.position = {x:520,y:40}
  mixed.nodes = mixed.nodes.filter(node=>node.kind!=='output'); mixed.edges = mixed.edges.filter(edge=>edge.target===mixedGenerator.id)
  const textNode = mixed.nodes.find(node=>node.kind==='prompt')!; textNode.text='固定镜头，动作自然连续'; textNode.position={x:20,y:240}
  const mixedAssets = [...media.filter(asset=>asset.kind==='image').slice(0,2), media.find(asset=>asset.kind==='video')!]
  mixedAssets.forEach((asset,index)=>{const id=randomUUID();mixed.nodes.push({id,kind:asset.kind==='image'?'image-reference':'video-reference',assetId:asset.id,position:{x:index===0?20:260,y:index===2?240:20}});mixed.edges.push({id:randomUUID(),source:id,target:mixedGenerator.id})})
  mixed.viewport={x:30,y:25,zoom:.8}
  await core.request({type:'generation.project.save',project:mixed})
  const mixedLoaded = new Promise<void>(resolve=>main.webContents.once('did-finish-load',()=>resolve()));main.webContents.reload();await mixedLoaded;await delay(500)
  await click('.nav-item[title="AI 创作"]');await click(`[data-id="${mixedGenerator.id}"] .generation-node`)
  for(const theme of ['light','dark']) for(const [width,height] of [[1060,720],[1320,900],[1600,1000],[2560,1400]]) {
    main.setSize(width,height); await value('界面主题',theme)
    const tiles = await js(`Array.from(document.querySelectorAll('.canvas-composer .canvas-reference,.canvas-composer .reference-add-tools>button')).map(element=>{const r=element.getBoundingClientRect();return {width:r.width,height:r.height,top:r.top}})`)
    assert.equal(tiles.length,5);assert.ok(tiles.every((tile:{width:number;height:number;top:number})=>Math.abs(tile.width-64)<1&&Math.abs(tile.height-64)<1&&Math.abs(tile.top-tiles[0].top)<1),'All reference types and add control share one square baseline')
    await capture(`composer-mixed-${theme}-${width}`)
  }
  const footerRect = () => js(`(()=>{const r=document.querySelector('.canvas-composer-bottom').getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height}})()`)
  const idleFooter = await footerRect(), fixtureJob={id:randomUUID(),projectId:mixed.id,nodeId:mixedGenerator.id,state:'running' as const,progress:.22,stage:'布局锁定测试 · 未执行推理',createdAt:new Date().toISOString(),updatedAt:new Date().toISOString()}
  core.store.saveGenerationJob(fixtureJob);await core.request({type:'generation.project.save',project:mixed});await delay(200)
  assert.deepEqual(await footerRect(),idleFooter,'Running state keeps composer and action layout fixed');await capture('composer-mixed-locked-dark')
  core.store.saveGenerationJob({...fixtureJob,state:'cancelled',progress:0,stage:'布局测试完成'});await core.request({type:'generation.project.save',project:mixed})
  await delay(200)
  assert.equal(await js(`document.querySelectorAll('.generation-node-image-reference>footer,.generation-node-video-reference>footer,.generation-node-prompt>footer').length`),0,'Materials have no repeated type captions')
  main.focus(); main.webContents.focus()
  await js(`document.querySelector('[data-id="${mixedGenerator.id}"] .generation-node>header>span').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`)
  await value('节点名称','窗边光影','HTMLInputElement');await key('Enter');await click('[aria-label="保存画布"]');await delay(200)
  assert.equal(core.store.generationProjects()[0].project.nodes.find(node=>node.id===mixedGenerator.id)?.name,'窗边光影')
  assert.equal(await js(`!!document.querySelector('[aria-label="节点名称"]')`),false,'Rename closes without leaving a permanent input over the drag handle')
  await click('[aria-label="画布操作帮助"]');await key('Delete')
  assert.equal(await js(`document.querySelectorAll('.generation-node').length`),mixed.nodes.length,'Help dialog isolates canvas deletion')
  await key('Escape');assert.equal(await js(`!!document.querySelector('.canvas-help')`),false)
  const renamed=core.store.generationProjects()[0].project
  // Keep the edge node partly visible after shared sidebar width changes.
  // Completely offscreen nodes are intentionally not rendered by React Flow.
  main.setSize(1320,900); await delay(200)
  const edgeX = await js(`document.querySelector('.generation-stage').getBoundingClientRect().width - 56`)
  renamed.nodes.find(node=>node.id===mixedGenerator.id)!.position={x:edgeX,y:650};renamed.viewport={x:0,y:0,zoom:1}
  await core.request({type:'generation.project.save',project:renamed})
  const edgeLoaded = new Promise<void>(resolve=>main.webContents.once('did-finish-load',()=>resolve())); main.webContents.reload(); await edgeLoaded; await delay(450)
  await click('.nav-item[title="AI 创作"]')
  for(const theme of ['light','dark']) {
    main.setSize(1320,900);await value('界面主题',theme);await delay(200)
    const edgeGeometry=await js(`(()=>{const r=document.querySelector('.canvas-composer').getBoundingClientRect(),s=document.querySelector('.generation-stage').getBoundingClientRect(),t=document.querySelector('.canvas-view-tools').getBoundingClientRect();return {x:r.x,right:r.right,bottom:r.bottom,stageLeft:s.left,stageRight:s.right,toolsTop:t.top}})()`)
    assert.ok(edgeGeometry.x>=edgeGeometry.stageLeft&&edgeGeometry.right<=edgeGeometry.stageRight&&edgeGeometry.bottom<edgeGeometry.toolsTop,'Edge composer remains visible above viewport tools')
    await capture(`canvas-cleanup-edge-${theme}`)
  }
  await runGenerationAttentionCheck(main, core, directory)
  nativeTheme.themeSource = 'system'
  writeFileSync(join(directory, 'generation-result.json'), JSON.stringify({ checks: ['semantic default graph', 'prompt editing', 'real node dragging', 'wire dragging updates references', 'port drop creates downstream', 'branch independence', 'undo and deletion', 'autosave persistence', 'project reload', 'native select keyboard', 'license gate', 'generated result binding fixture', 'missing package state', 'fixed chrome and canvas viewport', 'light and dark themes', '1060/1320/1600 layouts', 'renderer notice deduplication'], project: core.store.generationProjects()[0], geometries }, null, 2))
}
