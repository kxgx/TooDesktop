import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserWindow } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
const wait=(ms:number)=>new Promise(resolve=>setTimeout(resolve,ms))

// Disposable editor and renderer-only input; never starts an exclusive desktop session.
export async function checkForceFieldEditor(main:BrowserWindow,core:Application,directory:string,draftId:string){
  const js=(code:string)=>main.webContents.executeJavaScript(code)
  const click=async(selector:string)=>{await js(`document.querySelector(${JSON.stringify(selector)}).click()`);await wait(120)}
  const spec=()=>core.store.drafts().find(d=>d.spec.id===draftId)!.spec
  const latest=()=>spec().actions.findLast(a=>a.kind==='force-field')!
  main.setSize(1320,900);await wait(200)
  await click('[aria-label="回到开始"]');await click('.library-tabs button:first-child')
  await js(`[...document.querySelectorAll('.action-categories button')].find(e=>e.textContent==='力场').click()`)
  await click('[aria-label="添加定向推力"]');await wait(800)
  const field=latest();assert.equal(field.kind,'force-field');if(field.kind!=='force-field')throw Error('missing field')
  assert.equal(spec().tracks?.find(t=>t.id===field.trackId)?.group,'field')
  assert.equal(await js(`!!document.querySelector('[aria-label="力场作用范围"]')`),true)
  assert.equal(await js(`!!document.querySelector('[aria-label="力场方向手柄"]')`),true)
  await js(`[...document.querySelectorAll('[aria-label="推力方向"] button')].find(e=>e.textContent==='向左').click()`);await wait(750)
  assert.equal(latest().kind==='force-field'&&latest().angleDeg,180)
  await click('[aria-label="撤销"]');await wait(750);assert.equal(latest().kind==='force-field'&&latest().angleDeg,0)
  const point=await js(`(()=>{const r=document.querySelector('[aria-label="力场方向手柄"]').getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()`)
  main.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point})
  main.webContents.sendInputEvent({type:'mouseMove',button:'left',modifiers:['leftbuttondown'],x:point.x,y:point.y+25});await wait(150)
  main.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x:point.x,y:point.y+25});await wait(750)
  assert.notEqual(latest().kind==='force-field'&&latest().angleDeg,0)
  await click('[aria-label="撤销"]');await wait(750);assert.equal(latest().kind==='force-field'&&latest().angleDeg,0)
  // A held drag must not write an intermediate draft; Escape leaves no edit.
  const beforeCancelled=JSON.stringify(latest())
  const handle=await js("(()=>{const r=document.querySelector('.region-box .handle-se').getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()")
  main.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...handle})
  main.webContents.sendInputEvent({type:'mouseMove',button:'left',modifiers:['leftbuttondown'],x:handle.x+10,y:handle.y+10});await wait(750)
  assert.equal(JSON.stringify(latest()),beforeCancelled)
  main.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});main.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'})
  main.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x:handle.x+10,y:handle.y+10});await wait(750)
  assert.equal(JSON.stringify(latest()),beforeCancelled)
  // Direct drop onto the floor creates another lane for a simultaneous field.
  await js(`(()=>{const source=document.querySelector('[aria-label="添加向心吸引"]'),target=document.querySelector('.track-drop-new'),r=target.getBoundingClientRect(),dataTransfer=new DataTransfer();source.dispatchEvent(new DragEvent('dragstart',{bubbles:true,dataTransfer}));target.dispatchEvent(new DragEvent('drop',{bubbles:true,cancelable:true,dataTransfer,clientX:r.x+1,clientY:r.y+10}))})()`);await wait(850)
  assert.equal(latest().kind==='force-field'&&latest().forceType,'attract')
  assert.equal(spec().tracks?.filter(t=>t.group==='field').length,2)
  assert.equal(await js(`!!document.querySelector('[aria-label="中心减速"]')`),true)
  const geometry=()=>js(`(()=>{const r=e=>{const a=e.getBoundingClientRect();return [a.x,a.y,a.width,a.height]};return ['.appbar','.sequence-library','.sequence-inspector','.sequence-timeline'].map(s=>r(document.querySelector(s)))})()`)
  const screenshots=[]
  for(const [width,height] of [[1060,720],[1320,900],[1600,1000]]){
    main.setSize(width,height);await wait(200);let previous:unknown
    for(const mode of ['light','dark']){
      await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(mode)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`);await wait(180)
      const g=await geometry();if(previous)assert.deepEqual(g,previous);previous=g
      assert.equal(await js(`document.documentElement.scrollWidth<=innerWidth`),true)
      const file=`force-field-${width}-${mode}.png`;writeFileSync(join(directory,file),(await main.webContents.capturePage()).toPNG());screenshots.push(file)
    }
  }
  await click('[aria-label="显示全部力场"]')
  assert.ok(await js(`document.querySelectorAll('.force-field-guide').length>=1`))
  writeFileSync(join(directory,'force-field-editor-result.json'),JSON.stringify({checks:['button placement','force direction and undo','preview direction handle and undo','drop creates independent field lane','attraction controls','light/dark fixed geometry at three sizes','editor-only guides'],screenshots},null,2))
}
