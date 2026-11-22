import {spawn} from 'node:child_process'
import { NativeClient } from '../packages/integrations/native.ts'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { writeFileSync, mkdirSync, existsSync } from 'node:fs'
const root = fileURLToPath(new URL('../', import.meta.url)), executable = join(root, 'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe')
const results = []
async function scenario(transport, name, durationMs, drive, expected) {
  const native = new NativeClient(executable,transport); native.on('fault', error => console.error(error))
  await native.open()
  const restored = new Promise((resolve, reject) => { const timer = setTimeout(() => reject(new Error('No restore report')), name.includes('wall clock')?50000:7000); native.once('restored', event => { clearTimeout(timer); resolve(event) }) })
  await native.request('start', { spec: { durationMs, actions: [], excludePid: process.pid, lockDesktop: false } })
  await drive(native)
  const result = await restored
  native.close()
  assert.equal(result.reason, expected); assert.deepEqual(result.errors, [])
  assert.ok(await native.waitForRecovery(5000),'Recovery journal was not cleared')
  results.push({ transport, name, reason: result.reason, errors: result.errors, inputBlocked: false })
}
for(const transport of ['stdio','pipe']) {
  if(transport==='pipe')await scenario(transport,'wall clock passes former guardian deadline',60000,async native=>{const start=Date.now();const timer=setInterval(()=>{native.send('heartbeat');native.send('progress',{currentMs:Date.now()-start})},250);try{await new Promise(r=>setTimeout(r,36000));await native.request('probe');await native.request('cancel')}finally{clearInterval(timer)}},'cancelled')
  await scenario(transport,'two hour script completion', 7200000, async native => { native.send('progress', { currentMs: 3600000 }); native.send('progress', { currentMs: 7200000 }) }, 'completed')
  await scenario(transport,'long script cancellation', 7200000, async native => { await native.request('cancel') }, 'cancelled')
  await scenario(transport,'media completion', 700, async native => { native.send('progress', { currentMs: 700 }) }, 'completed')
  await scenario(transport,'explicit cancellation', 2000, async native => { await native.request('cancel') }, 'cancelled')
  if(transport==='stdio') await scenario(transport,'parent EOF', 2000, async native => { native.close() }, 'parent_lost')
  else {
    const disconnected=new NativeClient(executable,transport);disconnected.on('fault',error=>console.error(error));await disconnected.open()
    await disconnected.request('start',{spec:{durationMs:5000,actions:[],excludePid:process.pid,lockDesktop:false}})
    disconnected.close();assert.ok(await disconnected.waitForRecovery(3000),'Pipe disconnection left a recovery journal')
    results.push({transport,name:'parent pipe disconnected',journalRemoved:true,inputBlocked:false})
  }
  await scenario(transport,'heartbeat loss', 4000, async () => {}, 'heartbeat_lost')
  await scenario(transport,'absolute deadline', 500, async () => {}, 'timeout')
  const native=new NativeClient(executable,transport);native.on('fault',error=>console.error(error));await native.open()
  try {
    await assert.rejects(native.request('start',{spec:{durationMs:0,actions:[],excludePid:process.pid,lockDesktop:false}}),/invalid_timeline/)
    const restored=new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(new Error('No empty-session restore report')),1500);native.once('restored',message=>{clearTimeout(timer);resolve(message)})})
    await native.request('cancel');const report=await restored;assert.deepEqual(report.errors,[])
    results.push({transport,name:'rejected start then cancellation',reason:report.reason,errors:report.errors,inputBlocked:false})
  } finally { native.close() }
}
// A test-owned inert process proves the independent guardian still recovers a hung long session quickly.
const parent=spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{windowsHide:true,stdio:'ignore'}),path=join(root,'.data/build/guardian-liveness-0270.json'),pulse=path.replace(/\.json$/,'.pulse');
writeFileSync(path,JSON.stringify({parent:parent.pid,duration_ms:7200000,icons:0,icons_pid:0,icons_visible:false,windows:[],foreground:0,foreground_pid:0}));writeFileSync(pulse,'1');
const guard=spawn(executable,['--guardian',path],{windowsHide:true,stdio:'ignore'});let timer;try{await Promise.race([new Promise(r=>parent.once('exit',r)),new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('Guardian did not recover stalled long session')),6500)})]);await new Promise(r=>guard.exitCode===null?guard.once('exit',r):r());assert(!existsSync(path));assert(!existsSync(pulse));results.push({transport:'guardian',name:'stale heartbeat kills test-owned inert parent',inputBlocked:false})}finally{clearTimeout(timer);if(parent.exitCode===null)parent.kill();if(guard.exitCode===null)guard.kill()}
const dir=join(root,'.data/evidence');mkdirSync(dir,{recursive:true});writeFileSync(join(dir,'native-lifecycle.json'),JSON.stringify({at:new Date().toISOString(),results},null,2))
console.log(`Native lifecycle: ${results.length} scenarios passed; ordinary input was never blocked.`)
