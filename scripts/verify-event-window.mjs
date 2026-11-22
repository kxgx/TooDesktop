import assert from 'node:assert/strict'
import { readFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { NativeClient } from '../packages/integrations/native.ts'
const native = new NativeClient('native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe')
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
let journal, heartbeat, report, visual
native.on('fault', error => console.error(error.message))
native.on('journal', message => { journal = message.path })
native.on('restored', message => { report = message })
native.on('window-visual', message => { visual=message.active?message.hwnd:undefined })
const bounds = { x: .2, y: .15, width: .6, height: .65 }
const action = (kind, atMs, extra = {}) => ({ id: crypto.randomUUID(), kind, atMs, target: 'this-pc', bounds, durationMs: 1000, easing: 'linear', ...extra })
const inspect = hwnd => native.request('inspect-window', { hwnd })
try {
  await native.open()
  await native.request('start', { spec: { durationMs: 8000, excludePid: process.pid, lockDesktop: false, actions: [action('window-open', 0), action('window-move', 1000, { bounds: { x: .05, y: .05, width: .4, height: .4 } }), action('window-minimize', 3000), action('window-restore', 4000), action('window-maximize', 5000), action('window-restore', 6000), action('window-close', 7000)] } })
  heartbeat = setInterval(() => native.send('heartbeat'), 250)
  const window = JSON.parse(readFileSync(journal, 'utf8')).owned_window
  assert.ok(window?.hwnd)
  const advance = async time => { native.send('progress', { currentMs: time }); await delay(100); return inspect(visual??window.hwnd) }
  const opened = await advance(0), half = await advance(1500), moved = await advance(2000)
  assert.equal(opened.class ?? opened.rootClass, 'CabinetWClass')
  assert.ok(opened.visible)
  assert.ok(half.rect[0] < opened.rect[0] && half.rect[0] > moved.rect[0], 'Move interpolates instead of jumping')
  const minimized = await advance(3000), restored = await advance(4000), maximized = await advance(5000), restoredAgain = await advance(6000)
  assert.ok(minimized.minimized); assert.ok(!restored.minimized)
  assert.ok(maximized.maximized); assert.ok(!restoredAgain.maximized)
  native.send('progress', { currentMs: 7000 }); await delay(1200)
  await assert.rejects(inspect(window.hwnd), /window_unavailable/)
  native.send('progress', {currentMs:8000}); await delay(300)
  assert.equal(report?.reason,'completed')
  assert.deepEqual(report?.errors, [])
  mkdirSync('.data/evidence/event-window', { recursive: true })
  writeFileSync('.data/evidence/event-window/result.json', JSON.stringify({ opened, half, moved, minimized, restored, maximized, restoredAgain, report }, null, 2))
  for (const abrupt of [false, true]) {
    const client = new NativeClient('native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe')
    let ownJournal, restoredReport, ownVisual
    client.on('fault', () => {}); client.on('journal', m => { ownJournal = m.path }); client.on('restored', m => { restoredReport = m })
    client.on('window-visual',m=>{if(m.active)ownVisual=m.hwnd})
    try {
      await client.open(); await client.request('start', { spec: { durationMs: 5000, excludePid: process.pid, lockDesktop: false, actions: [action('window-open', 0),action('window-move',0,{bounds:{x:.3,y:.2,width:.4,height:.45},durationMs:4000})] } })
      const saved = JSON.parse(readFileSync(ownJournal, 'utf8')); client.send('progress', { currentMs: 0 }); await delay(150)
      assert.ok(ownVisual,'Resize has a live DWM representation before cancellation/crash')
      if (abrupt) process.kill(saved.parent); else client.send('cancel')
      for (let i = 0; i < 50; i++) { try { await inspect(saved.owned_window.hwnd); await delay(100) } catch { break } }
      await assert.rejects(inspect(saved.owned_window.hwnd), /window_unavailable/)
      await assert.rejects(inspect(ownVisual), /window_unavailable/)
      if (!abrupt) { for (let i=0;i<30 && !restoredReport;i++) await delay(100); assert.deepEqual(restoredReport?.errors, []) }
    } finally { client.close(); assert.ok(await client.waitForRecovery()) }
  }
  report=undefined
  await native.request('start',{spec:{durationMs:5000,excludePid:process.pid,lockDesktop:false,actions:[action('window-open',0),action('window-move',1000,{bounds:{x:.4,y:.25,width:.4,height:.5},durationMs:2500}),action('window-minimize',1300),action('window-close',4000)]}})
  const clockWindow=JSON.parse(readFileSync(journal,'utf8')).owned_window
  native.send('progress',{currentMs:1000});await delay(300)
  const stalled=await inspect(visual??clockWindow.hwnd)
  await delay(200)
  assert.deepEqual((await inspect(visual??clockWindow.hwnd)).rect,stalled.rect,'No drifting through a stalled video')
  native.send('progress',{currentMs:1290});await delay(150)
  const boundary=await inspect(visual??clockWindow.hwnd)
  await delay(120)
  assert.deepEqual((await inspect(visual??clockWindow.hwnd)).rect,boundary.rect,'Interpolation waits at the next window action')
  assert.equal((await inspect(clockWindow.hwnd)).minimized,false,'A future minimize is never predicted')
  native.send('progress',{currentMs:1300});await delay(150)
  assert.equal((await inspect(clockWindow.hwnd)).minimized,true)
  native.send('cancel');await delay(300)
  assert.equal(report?.reason,'cancelled');assert.deepEqual(report.errors,[])
  console.log('Real Explorer open / DWM resize / final position / minimize / restore / maximize / close passed; active resize cancellation and native crash clean both source and representation; input suppression disabled.')
} finally { clearInterval(heartbeat); native.send('cancel'); await delay(200); native.close(); assert.ok(await native.waitForRecovery()) }
