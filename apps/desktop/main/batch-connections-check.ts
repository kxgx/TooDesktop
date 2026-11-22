import type { BrowserWindow } from 'electron'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'
import { createGenerationProject } from '../../../packages/generation/project.ts'
import { newGenerationNode } from '../../../packages/generation/graph.ts'

export async function checkBatchConnections(main:BrowserWindow,core:Application,directory:string) {
  const js=(code:string)=>main.webContents.executeJavaScript(code), wait=(ms:number)=>new Promise(resolve=>setTimeout(resolve,ms))
  const capture=async(name:string)=>writeFileSync(join(directory,`${name}.png`),(await main.webContents.capturePage()).toPNG())
  async function click(selector:string) { await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await wait(120) }
  const center=(selector:string)=>js(`(()=>{const b=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();return {x:Math.round(b.x+b.width/2),y:Math.round(b.y+b.height/2)}})()`)
  async function pointerClick(selector:string,shift=false) { const point=await center(selector),modifiers=shift?['shift']:[];if(shift)main.webContents.sendInputEvent({type:'keyDown',keyCode:'Shift'});main.webContents.sendInputEvent({type:'mouseMove',...point,modifiers});main.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point,modifiers});main.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...point,modifiers});if(shift)main.webContents.sendInputEvent({type:'keyUp',keyCode:'Shift'});await wait(180) }
  async function drag(from:{x:number;y:number},to:{x:number;y:number},name?:string) {
    main.webContents.sendInputEvent({type:'mouseMove',...from});main.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...from});await wait(60)
    for(let step=1;step<=6;step++){main.webContents.sendInputEvent({type:'mouseMove',button:'left',modifiers:['leftbuttondown'],x:Math.round(from.x+(to.x-from.x)*step/6),y:Math.round(from.y+(to.y-from.y)*step/6)});await wait(30)}
    if(name){assert.equal(await js(`document.querySelectorAll('.canvas-batch-wires path').length`),2);await capture(name)}
    main.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...to});await wait(220)
  }
  async function save(){await click('[aria-label="保存画布"]');await wait(180);return core.store.generationProject(project.id)}
  const assets=core.store.assets().filter(asset=>asset.kind==='image'), project=createGenerationProject('批量连接验收')
  const generator=project.nodes.find(node=>node.kind==='h3-generate')!;generator.position={x:540,y:180};generator.prompt='批量连接测试'
  const images=assets.slice(0,2).map((asset,index)=>({...newGenerationNode('image-reference',{x:70,y:110+index*230}),assetId:asset.id}))
  assert.equal(images.length,2)
  project.nodes=[generator,...images];project.edges=[]
  await core.request({type:'generation.project.save',project});await wait(180)
  await js(`Array.from(document.querySelectorAll('.generation-project-list button')).find(button=>button.textContent.includes('批量连接验收')).click()`);await wait(220)
  const node=(id:string)=>`.react-flow__node[data-id="${id}"]`
  async function selectBoth(){await pointerClick(`${node(images[0].id)} .canvas-node-body`);await pointerClick(`${node(images[1].id)} .canvas-node-body`,true);assert.equal(await js(`document.querySelectorAll('.generation-node.selected').length`),2);assert.equal(await js(`document.querySelectorAll('.canvas-node-tools').length`),0,'Multi-selection uses one shared toolbar')}
  await selectBoth()
  const viewport=await js(`document.querySelector('.react-flow__viewport').style.transform`)
  for(const mode of ['light','dark']) {
    await js(`(()=>{const select=document.querySelector('[aria-label="界面主题"]');select.value='${mode}';select.dispatchEvent(new Event('change',{bubbles:true}))})()`)
    for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]) {main.setSize(width,height);await wait(150);const box=await js(`(()=>{const b=document.querySelector('.canvas-batch-port').getBoundingClientRect();return {x:b.x,y:b.y,right:b.right,bottom:b.bottom,width:b.width,height:b.height,w:innerWidth,h:innerHeight}})()`);assert.ok(box.x>=0 && box.y>=0 && box.right<=box.w && box.bottom<=box.h && box.width>=30 && box.height>=30);await capture(`batch-${mode}-${width}`)}
  }
  assert.equal(await js(`document.querySelector('.react-flow__viewport').style.transform`),viewport,'Selection and layout checks do not reframe the canvas')
  await drag(await center('.canvas-batch-port'),await center(`${node(generator.id)} .canvas-node-body`),'batch-drag-two-wires')
  let saved=await save();assert.equal(saved.edges.length,2);assert.deepEqual(saved.edges.map(edge=>edge.role),['first-frame','last-frame'])
  assert.ok(saved.nodes.filter(n=>n.kind==='image-reference').every(n=>!('role' in n)))
  await click('[aria-label="撤销画布操作"]');saved=await save();assert.equal(saved.edges.length,0,'One undo removes the whole batch')
  await selectBoth();const port=await center('.canvas-batch-port')
  await drag(port,{x:port.x+630,y:port.y+260})
  assert.ok(await js(`document.querySelector('[aria-label="批量连接目标"]').textContent.includes('新建视频生成')`))
  await click('.canvas-batch-menu>button');saved=await save();assert.equal(saved.nodes.length,4);assert.equal(saved.edges.length,2)
  await click('[aria-label="撤销画布操作"]');saved=await save();assert.equal(saved.nodes.length,3);assert.equal(saved.edges.length,0,'One undo removes new target and all incoming wires')
  // Keyboard-accessible target menu uses the same transaction as dragging.
  await selectBoth();await js(`document.querySelector('[aria-label="选择批量连接目标"]').focus()`)
  main.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});main.webContents.sendInputEvent({type:'char',keyCode:'\r'});main.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});await wait(150)
  await capture('batch-target-menu-dark');await js(`document.querySelector('.canvas-batch-targets>button').focus()`)
  main.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});main.webContents.sendInputEvent({type:'char',keyCode:'\r'});main.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});saved=await save();assert.equal(saved.edges.length,2)
  // One old and one new input: reusing a full frame target must leave it untouched.
  const extra={...newGenerationNode('image-reference',{x:300,y:500}),assetId:assets[2]?.id||assets[0].id}
  const full={...saved,nodes:[...saved.nodes,extra]};await core.request({type:'generation.project.save',project:full})
  await new Promise<void>(resolve=>{main.webContents.once('did-finish-load',()=>resolve());main.reload()})
  for(let i=0;i<30 && !await js(`!!document.querySelector('.nav-item')`);i++)await wait(100)
  await click('.nav-item[title="AI 创作"]');await wait(150)
  await pointerClick(`${node(images[0].id)} .canvas-node-body`);await pointerClick(`${node(extra.id)} .canvas-node-body`,true)
  await drag(await center('.canvas-batch-port'),await center(`${node(generator.id)} .canvas-node-body`),'batch-capacity-preview')
  assert.ok(await js(`document.querySelector('.canvas-batch-error').textContent.includes('已有图片')`));await capture('batch-capacity-error-dark')
  assert.equal((await save()).edges.length,2,'Invalid batch cannot partially connect or replace existing slots')
  writeFileSync(join(directory,'batch-connections.json'),JSON.stringify({checks:['real shift multi-select','single shared toolbar','six theme/size captures','constant screen-space hit area','two live preview wires','drop on existing target body','independent frame slots','one-step undo','drop on empty canvas creates connected target','keyboard-accessible target menu','capacity rejection is atomic'],projectId:project.id},null,2))
}
