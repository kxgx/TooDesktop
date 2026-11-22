import { spawn } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { performance } from 'node:perf_hooks'
import { createAction, createIconScenePlayer, motionPresets } from '../packages/events/animation.ts'

const root = fileURLToPath(new URL('../', import.meta.url))
const directory = join(root, '.data', `icon-performance-${Date.now()}`)
mkdirSync(directory, { recursive: true })

const bounds = { x: 0, y: 0, width: 4000, height: 2500 }
const desktop = {
  bounds,
  primary: bounds,
  displays: [{ bounds, workArea: bounds, primary: true }],
  iconsVisible: true,
  icons: Array.from({ length: 500 }, (_, index) => ({ id: `benchmark-${index}`, name: `图标 ${index}`, x: 20 + index % 20 * 198, y: 20 + Math.floor(index / 20) * 98, width: 100, height: 92, imageSize: 48, image: 'data:image/png;base64,AA==' }))
}
const action = { ...createAction('icons-fall', 250), durationMs: 2400, staggerMs: 0, order: 'center-out', style: 'tumble', settleAtBottom: true, motion: structuredClone(motionPresets.explode.motion) }
const created = performance.now(), player = createIconScenePlayer([action], desktop), setupMs = performance.now() - created
const started = performance.now()
for (let frame = 0; frame < 240; frame++) player.evaluate(frame * 1000 / 60)
const pure = { iconCount: 500, frames: 240, setupMs, totalMs: performance.now() - started }
pure.averageMs = pure.totalMs / pure.frames
if (pure.averageMs > 4) throw new Error(`500刚体接触求解超过4ms帧预算：${pure.averageMs.toFixed(2)} ms`)

const legacyPlayer=createIconScenePlayer([{...action,motion:structuredClone(motionPresets.legacy.motion)}],desktop), legacyStart=performance.now();
for(let frame=0;frame<240;frame++)legacyPlayer.evaluate(frame*1000/60);
const legacyAverageMs=(performance.now()-legacyStart)/240;
if(legacyAverageMs>1)throw new Error('Classic analytic path exceeds original 1ms budget');

const fieldCount=Math.max(0,Math.min(8,Number(process.env.TOO_PERF_FIELDS)||0))
const fieldResults=[]
for(const count of [1,4,8]){
 const fields=Array.from({length:count},(_,i)=>({...createAction('force-field',250),durationMs:5000,forceType:i%3===0?'attract':i%3===1?'repel':'directional',angleDeg:i*45-180,strength:.6}))
 const player=createIconScenePlayer([action,...fields],desktop),start=performance.now()
 for(let frame=0;frame<240;frame++)player.evaluate(frame*1000/60)
 const averageMs=(performance.now()-start)/240;fieldResults.push({count,averageMs})
 console.log('500 icons, '+count+' fields: '+averageMs.toFixed(3)+' ms/frame')
 if(averageMs>4)throw Error('Force fields exceed the 4ms contact budget: '+averageMs)
}
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--icon-performance-check'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: directory }, stdio: 'inherit' })
const timer = setTimeout(() => { child.kill(); console.error('500 icon Electron performance check timed out'); process.exitCode = 1 }, 45000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw new Error(`Electron exited: ${code}`)
const renderer = JSON.parse(readFileSync(join(directory, 'icon-performance-result.json'), 'utf8'))
const result = { pureScenePlayer: pure, legacyAverageMs, fieldResults, renderer }
writeFileSync(join(directory, 'benchmark-result.json'), JSON.stringify(result, null, 2))
console.log(`500 icons: scene ${pure.averageMs.toFixed(3)} ms/frame, renderer ${renderer.averageUpdateMs.toFixed(3)} ms/update at ${renderer.updatesPerSecond.toFixed(1)} Hz`)
console.log(`Evidence: ${directory}`)
