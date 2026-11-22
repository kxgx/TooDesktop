import type { BrowserWindow } from 'electron'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { captureAssistantFrame } from './assistant-capture.ts'

/** Inspect the actual shared controls in each product surface, including open native pickers. */
export async function checkSelectGeometry(main: BrowserWindow, directory: string, name: string, selector = 'select.ui-select') {
  const js = (code: string) => main.webContents.executeJavaScript(code, true)
  const count = await js(`(()=>{const list=[...document.querySelectorAll(${JSON.stringify(selector)})].filter(s=>{const r=s.getBoundingClientRect();return r.width>0&&r.top>=0&&r.bottom<=innerHeight&&!s.disabled&&s.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))});list.forEach((s,i)=>s.dataset.geometryCheck=String(i));return list.length})()`)
  const records = []
  for (let i = 0; i < count; i++) {
    const selector = `select[data-geometry-check="${i}"]`
    const original = await js(`document.querySelector('${selector}').value`)
    await js(`(()=>{const s=document.querySelector('${selector}');s.focus();s.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));s.showPicker()})()`)
    await new Promise(r => setTimeout(r, 60))
    const geometry = await js(`(()=>{
      const s=document.querySelector('${selector}'), b=s.querySelector('button'), r=s.getBoundingClientRect(),br=b.getBoundingClientRect(),bs=getComputedStyle(b),p=getComputedStyle(s,'::picker(select)');
      const width=parseFloat(p.width),height=parseFloat(p.height),x=p.left==='auto'?innerWidth-parseFloat(p.right)-width:parseFloat(p.left),y=p.top==='auto'?innerHeight-parseFloat(p.bottom)-height:parseFloat(p.top);
      return {label:s.getAttribute('aria-label')||s.title||'select',open:s.matches(':open'),x,y,width,height,viewport:[innerWidth,innerHeight],up:s.dataset.openUp==='true',end:s.dataset.alignEnd==='true',trigger:{x:r.x,y:r.y,width:r.width,height:r.height},innerFits:br.left>=r.left-1&&br.right<=r.right+1&&br.top>=r.top-1&&br.bottom<=r.bottom+1,padding:bs.padding,icons:[...b.querySelectorAll('svg')].map(icon=>{const ir=icon.getBoundingClientRect();return Math.abs(ir.y+ir.height/2-br.y-br.height/2)})}
    })()`)
    records.push(geometry)
    const detail = `${name}: ${JSON.stringify(geometry)}`
    assert(geometry.open && geometry.innerFits && geometry.padding === '0px', detail)
    assert(geometry.icons.every((offset: number) => offset <= 1), detail)
    assert(geometry.x >= 11 && geometry.y >= 0 && geometry.x + geometry.width <= geometry.viewport[0] - 11 && geometry.y + geometry.height <= geometry.viewport[1] - 8, detail)
    assert(Math.abs((geometry.end ? geometry.x + geometry.width : geometry.x) - (geometry.end ? geometry.trigger.x + geometry.trigger.width : geometry.trigger.x)) < 1, detail)
    assert(Math.abs((geometry.up ? geometry.y + geometry.height + 4 : geometry.y - 4) - (geometry.up ? geometry.trigger.y : geometry.trigger.y + geometry.trigger.height)) < 1, detail)
    writeFileSync(join(directory, `${name}-select-${i}.png`), (await captureAssistantFrame(main)).toPNG())
    main.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Escape' }); main.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Escape' })
    await new Promise(r => setTimeout(r, 30))
    assert.equal(await js(`document.querySelector('${selector}').value`), original)
    assert.equal(await js(`document.querySelector('${selector}').matches(':open')`), false)
  }
  await js(`document.querySelectorAll('[data-geometry-check]').forEach(s=>delete s.dataset.geometryCheck)`)
  writeFileSync(join(directory, `${name}-selects.json`), JSON.stringify(records, null, 2))
}
