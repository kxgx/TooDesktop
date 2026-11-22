import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

// CDP controls this disposable app's renderer only; no OS input or performance start.
export async function checkPrimaryRegionUI(socket, directory) {
  let id = 1000
  async function send(method, params = {}) {
    const key = ++id
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { socket.removeEventListener('message', receive); reject(Error(method + ' timeout')) }, 15000)
      function receive(event) {
        const value = JSON.parse(event.data); if (value.id !== key) return
        clearTimeout(timer); socket.removeEventListener('message', receive)
        if (value.error) reject(Error(JSON.stringify(value.error))); else resolve(value.result)
      }
      socket.addEventListener('message', receive); socket.send(JSON.stringify({ id: key, method, params }))
    })
  }
  async function js(expression) { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); assert(!r.exceptionDetails, JSON.stringify(r.exceptionDetails)); return r.result.value }
  const wait = ms => new Promise(r => setTimeout(r, ms))
  const click = async selector => { await js(`document.querySelector(${JSON.stringify(selector)}).click()`); await wait(150) }
  await click('.nav-item[title="演出编辑器"]')
  await click('[data-event-id="8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3"]')
  for (let i = 0; i < 40 && !await js('!!document.querySelector(".sequence-track.field .sequence-clip")'); i++) await wait(200)
  await click('.sequence-track.field .sequence-clip'); await click('[aria-label="调整范围"]')
  const measurements = []
  for (const [width, height] of [[1060,720],[1320,900],[1600,1000]]) {
    await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false })
    for (const mode of ['light','dark']) {
      await js(`(()=>{const e=document.querySelector('[aria-label="界面主题"]');Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(e,${JSON.stringify(mode)});e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
      await wait(220)
      const geometry = await js(`(()=>{const s=document.querySelector('.sequence-stage').getBoundingClientRect(),r=document.querySelector('.region-box').getBoundingClientRect();return {left:(r.left-s.left)/s.width,top:(r.top-s.top)/s.height,width:r.width/s.width,height:r.height/s.height,theme:document.documentElement.dataset.theme}})()`)
      assert(Math.abs(geometry.left) < .005 && Math.abs(geometry.top) < .005, JSON.stringify(geometry))
      assert(Math.abs(geometry.width-1) < .005 && Math.abs(geometry.height-1) < .005, JSON.stringify(geometry))
      assert.equal(geometry.theme, mode)
      measurements.push({ width, height, ...geometry })
      const image = await send('Page.captureScreenshot', { format: 'png' })
      writeFileSync(join(directory, `primary-region-${width}-${mode}.png`), Buffer.from(image.data, 'base64'))
    }
  }
  // Resize a primary-relative box through the real renderer pointer handlers.
  const before = await js(`(()=>{const r=document.querySelector('.region-box .handle-e').getBoundingClientRect(),s=document.querySelector('.sequence-stage').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2,width:s.width}})()`)
  await send('Input.dispatchMouseEvent', { type:'mousePressed', x:before.x, y:before.y, button:'left', clickCount:1 })
  await send('Input.dispatchMouseEvent', { type:'mouseMoved', x:before.x-before.width*.2, y:before.y, button:'left', buttons:1 })
  await send('Input.dispatchMouseEvent', { type:'mouseReleased', x:before.x-before.width*.2, y:before.y, button:'left', clickCount:1 })
  await wait(850)
  const saved = await js(`(async()=>{const s=(await window.too.request({type:'snapshot'})).data;return s.drafts.find(d=>d.spec.id==='8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3').spec.actions.find(a=>a.kind==='force-field')})()`)
  assert.equal(saved.coordinateSpace,'primary'); assert(Math.abs(saved.region.width-.8)<.02, JSON.stringify(saved.region))
  await click('[aria-label="撤销"]'); await wait(850)
  await send('Emulation.clearDeviceMetricsOverride')
  await click('[aria-label="返回演出库"]')
  writeFileSync(join(directory,'primary-region-ui.json'),JSON.stringify({measurements,resize:saved.region,coordinateSpace:saved.coordinateSpace},null,2))
  console.log('Default primary region aligned in light/dark at three sizes; pointer resize and autosave passed')
}
