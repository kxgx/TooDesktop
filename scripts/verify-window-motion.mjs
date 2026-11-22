import assert from 'node:assert/strict'
import { readFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { NativeClient } from '../packages/integrations/native.ts'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { resolve } from 'node:path'

// Sample the real Explorer HWND from a second process, without desktop input hooks.
// Keep the production media-report cadence (~48 ms) so native interpolation is tested.
const executable = 'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe'
const owner = new NativeClient(executable), observer = new NativeClient(executable)
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
const label = process.argv.includes('--baseline') ? 'before' : 'after'
const phases = [
  { name: 'move', atMs: 500, bounds: { x: .5, y: .12, width: .45, height: .5 } },
  { name: 'enlarge', atMs: 3200, bounds: { x: .15, y: .08, width: .8, height: .85 } },
  { name: 'shrink', atMs: 5900, bounds: { x: .3, y: .2, width: .4, height: .45 } },
]
const bounds = { x: .08, y: .1, width: .45, height: .5 }
const action = (kind, atMs, extra = {}) => ({ id: crypto.randomUUID(), kind, atMs, target: 'this-pc', bounds, durationMs: 2200, easing: 'linear', ...extra })
let journal, report, heartbeat, progress, visual
const captures=[], captured=new Set()
owner.on('window-visual', message => { visual=message.active?message.hwnd:undefined })
owner.on('journal', message => { journal = message.path })
owner.on('restored', message => { report = message })
owner.on('fault', error => console.error(error.message)); observer.on('fault', error => console.error(error.message))
try {
  await owner.open(); await observer.open()
  await owner.request('start', { spec: { durationMs: 9000, excludePid: process.pid, lockDesktop: false, actions: [action('window-open', 0), ...phases.map(p => action('window-move', p.atMs, { bounds: p.bounds })), action('window-close', 8600)] } })
  const window = JSON.parse(readFileSync(journal, 'utf8')).owned_window
  assert.ok(window?.hwnd)
  const started = performance.now(), samples = []
  mkdirSync('.data/evidence/window-motion', { recursive: true })
  owner.send('progress', { currentMs: 0 })
  heartbeat = setInterval(() => owner.send('heartbeat'), 250)
  progress = setInterval(() => owner.send('progress', { currentMs: Math.min(9000, Math.round(performance.now() - started)) }), 48)
  while (performance.now() - started < 8400) {
    const hwnd=visual??window.hwnd
    let state
    try{state=await observer.request('inspect-window', {hwnd})}catch(error){if(hwnd===window.hwnd)throw error;continue}
    assert.equal(state.topmost,false,'Motion never creates a topmost window')
    samples.push({ ms: performance.now() - started, rect: state.rect, surface:hwnd===window.hwnd?'Explorer':'DWM live representation' })
    const phase=phases.find(p=>performance.now()-started>p.atMs+500&&performance.now()-started<p.atMs+1000)
    if(process.argv.includes('--capture')&&phase&&!captured.has(phase.name)) {
      captured.add(phase.name)
      captures.push(promisify(execFile)('powershell.exe',['-NoProfile','-ExecutionPolicy','Bypass','-File','scripts/capture-motion-window.ps1','-WindowHandle',String(hwnd),'-OutputPath',resolve(`.data/evidence/window-motion/${phase.name}.png`)],{windowsHide:true}))
    }
    await delay(8)
  }
  for (let i = 0; i < 40 && !report; i++) await delay(50)
  assert.equal(report?.reason, 'completed'); assert.deepEqual(report.errors, [])
  await Promise.all(captures)
  await assert.rejects(observer.request('inspect-window', { hwnd: window.hwnd }), /window_unavailable/)
  const opening=samples.find(s=>s.ms>150&&s.ms<450)
  assert.ok(opening)
  const workWidth=(opening.rect[2]-opening.rect[0])/.45, workHeight=(opening.rect[3]-opening.rect[1])/.5
  const origin=[opening.rect[0]-.08*workWidth,opening.rect[1]-.1*workHeight]
  const endpoints=phases.map(phase=>{
    const settled=samples.find(s=>s.ms>phase.atMs+2350&&s.ms<phase.atMs+2550)
    assert.equal(settled?.surface,'Explorer','The real window returns after resizing')
    const expected=[origin[0]+phase.bounds.x*workWidth,origin[1]+phase.bounds.y*workHeight,origin[0]+(phase.bounds.x+phase.bounds.width)*workWidth,origin[1]+(phase.bounds.y+phase.bounds.height)*workHeight]
    assert.ok(settled.rect.every((n,i)=>Math.abs(n-expected[i])<=3),`${phase.name}: final real bounds differ from the script`)
    return {name:phase.name,rect:settled.rect}
  })
  const measurements = phases.map(phase => {
    const frames = samples.filter(s => s.ms >= phase.atMs + 150 && s.ms < phase.atMs + 2050)
    const changes = frames.filter((s, i) => i && s.rect.some((v, j) => v !== frames[i - 1].rect[j]))
    const gaps = changes.slice(1).map((s, i) => s.ms - changes[i].ms).sort((a, b) => a - b)
    const percentile = fraction => Math.round((gaps[Math.min(gaps.length - 1, Math.floor(gaps.length * fraction))] ?? 0) * 10) / 10
    return { name: phase.name, changes: changes.length, updatesPerSecond: Math.round(changes.length / ((frames.at(-1).ms - frames[0].ms) / 1000) * 10) / 10, medianGapMs: percentile(.5), p95GapMs: percentile(.95), maxGapMs: percentile(1) }
  })
  const output = { label, inputSuppressed: false, mediaReportMs: 48, measurements, endpoints, report, samples }
  mkdirSync('.data/evidence/window-motion', { recursive: true })
  writeFileSync(`.data/evidence/window-motion/${label}.json`, JSON.stringify(output, null, 2))
  console.log(JSON.stringify({ label, measurements, cleanup: report.reason }, null, 2))
  if (label === 'after') for (const result of measurements) {
    assert.ok(result.updatesPerSecond >= 45, `${result.name}: insufficient real HWND position updates`)
    assert.ok(result.p95GapMs < 40, `${result.name}: visible stepping remains`)
  }
} finally {
  clearInterval(heartbeat); clearInterval(progress)
  owner.send('cancel'); await delay(200); owner.close(); observer.close()
  assert.ok(await owner.waitForRecovery())
}
