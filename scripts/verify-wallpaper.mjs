import { LivelyBackend } from '../packages/integrations/lively.ts'
import { NativeClient } from '../packages/integrations/native.ts'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { mkdirSync, writeFileSync, statSync, readFileSync } from 'node:fs'
import { createHash, randomUUID } from 'node:crypto'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { createConnection } from 'node:net'
import assert from 'node:assert/strict'
const root=fileURLToPath(new URL('../',import.meta.url)),evidence=join(root,'.data/evidence/wallpaper')
const exec=promisify(execFile),delay=ms=>new Promise(resolve=>setTimeout(resolve,ms))
// Read-only verification through mpv's documented JSON IPC. All playback changes
// still use the production Lively adapter and its public CLI.
async function property(pipe,name) {
  return new Promise((resolve,reject)=>{
    const socket=createConnection(pipe),timer=setTimeout(()=>finish(new Error(`mpv ${name} timed out`)),3000)
    let buffer='',done=false
    function finish(error,value) { if(done)return;done=true;clearTimeout(timer);socket.destroy();error?reject(error):resolve(value) }
    socket.setEncoding('utf8')
    socket.once('connect',()=>socket.write(JSON.stringify({command:['get_property',name],request_id:1})+'\n'))
    socket.on('error',error=>finish(error))
    socket.on('data',chunk=>{
      buffer+=chunk
      let end
      while((end=buffer.indexOf('\n'))>=0) {
        const line=buffer.slice(0,end);buffer=buffer.slice(end+1)
        try { const reply=JSON.parse(line);if(reply.request_id===1)finish(reply.error==='success'?null:new Error(reply.error),reply.data) }
        catch(error){finish(error)}
      }
    })
    socket.once('close',()=>{if(!done)finish(new Error('mpv pipe closed before reply'))})
  })
}
async function playerPipe(source) {
  const script="[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process -Filter \"name = 'mpv.exe'\" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($env:TOO_LIVELY_ROOT, [StringComparison]::OrdinalIgnoreCase) } | Select-Object ProcessId,CreationDate,CommandLine)"
  const {stdout}=await exec('powershell.exe',['-NoProfile','-Command',script],{windowsHide:true,timeout:10000,env:{...process.env,TOO_LIVELY_ROOT:join(root,'.runtime/lively')+'\\'}})
  const players=JSON.parse(stdout.replace(/^\uFEFF/,'')),seen=[],matches=[]
  for(const player of players) {
    const match=/--input-ipc-server=(?:"([^"]+)"|(\S+))/.exec(player.CommandLine)
    if(!match)continue
    const name=match[1]??match[2],pipe=name.startsWith('\\\\.\\pipe\\')?name:'\\\\.\\pipe\\'+name
    const path=String(await property(pipe,'path'));seen.push(path)
    if(path.toLowerCase()===source.toLowerCase()){matches.push({pipe,created:new Date(player.CreationDate).getTime()});continue}
    // Lively may copy imported media to its library. Confirm the exact bytes.
    const hash=file=>createHash('sha256').update(readFileSync(file)).digest('hex')
    if(hash(path)===hash(source))matches.push({pipe,created:new Date(player.CreationDate).getTime()})
  }
  if(matches.length)return matches.sort((a,b)=>b.created-a.created)[0].pipe
  throw new Error(`The test wallpaper player was not found (${players.length} managed players, paths: ${JSON.stringify(seen)})`)
}
async function waitProperty(pipe,name,expected) {
  const started=Date.now();let value
  do { value=await property(pipe,name);if(value===expected)return {value,elapsedMs:Date.now()-started};await delay(200) } while(Date.now()-started<4000)
  assert.equal(value,expected,`mpv ${name} did not reach ${expected} within 4 seconds`)
}
mkdirSync(evidence,{recursive:true})
const backend=new LivelyBackend(join(root,'.runtime/lively/Lively.exe'),evidence,join(process.env.LOCALAPPDATA,'Lively Wallpaper'),undefined,undefined,join(root,'.runtime/dotnet')),results=[]
let desktop,desktopClock
try {
  desktop=new NativeClient(join(root,'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe'))
  desktop.on('fault',error=>results.push({nativeFault:String(error)}))
  desktop.on('restored',message=>results.push({desktopRestoration:message}))
  await desktop.open()
  const layout=await desktop.request('desktop-layout'),monitors=Array.from({length:Math.max(1,layout.displays.length)},(_,index)=>index+1)
  const image=join(root,'resources/samples','浮光 · 苔绿.png'),video=join(root,'resources/samples','浮光流动 · 动态样例.webm')
  const plans=[
    {name:'duplicate',plan:{layout:'duplicate',fit:'contain',monitors,targets:[{path:image}]}},
    {name:'span',plan:{layout:'span',fit:'stretch',monitors,targets:[{path:video}]}},
    {name:'per-display',plan:{layout:'per',fit:'cover',monitors,targets:monitors.map((monitor,index)=>({path:index%2?image:video,monitor}))}},
    {name:'single',plan:{layout:'per',fit:'cover',monitors,targets:[{path:video,monitor:1}]}}
  ]
  for(const item of plans){
    const start=Date.now();await backend.apply(item.plan);await backend.settings(false,0)
    const frame=join(evidence,`${item.name}.jpg`);await backend.capture(frame)
    await new Promise(r=>setTimeout(r,500))
    results.push({layout:item.name,monitors,elapsedMs:Date.now()-start,frame,bytes:statSync(frame).size})
  }
  // Lively deliberately pauses obscured desktops. Temporarily reveal the real
  // desktop through the bounded production action; input remains available.
  await desktop.request('start',{spec:{durationMs:15000,actions:[{id:randomUUID(),kind:'show-desktop',atMs:0}],excludePid:process.pid,lockDesktop:false}})
  const clockStart=Date.now()
  desktopClock=setInterval(()=>{desktop.send('heartbeat');desktop.send('progress',{currentMs:Date.now()-clockStart})},100)
  await delay(800)
  const pipe=await playerPipe(join(root,'resources/samples','浮光流动 · 动态样例.webm'))
  await backend.settings(true,0);await delay(800)
  assert.equal(await property(pipe,'pause'),true)
  const pausedAt=await property(pipe,'time-pos');await delay(800)
  const pausedEnd=await property(pipe,'time-pos');assert.ok(Math.abs(pausedEnd-pausedAt)<0.05,'Paused video clock advanced')
  results.push({pause:true,pausedAt,pausedEnd})
  await backend.settings(false,37)
  results.push({resumeAcknowledgement:await waitProperty(pipe,'pause',false)})
  const volume=(await waitProperty(pipe,'volume',37)).value
  const resumedAt=await property(pipe,'time-pos');await delay(800)
  const resumedEnd=await property(pipe,'time-pos');assert.ok(Math.abs(resumedEnd-resumedAt)>0.15,'Resumed video clock did not advance')
  results.push({resume:true,resumedAt,resumedEnd,volume})
  await backend.settings(false,0);await delay(200);assert.equal(await property(pipe,'volume'),0)
  results.push({mutedVolume:0})
} catch(error) { results.push({error:String(error)});throw error }
finally {
  try {
    clearInterval(desktopClock)
    if(desktop) { try { await desktop.request('cancel');assert.ok(await desktop.waitForRecovery(5000),'Desktop recovery timed out') } finally { desktop.close() } }
  } finally {
    try { await backend.close() } finally { writeFileSync(join(evidence,'result.json'),JSON.stringify({at:new Date().toISOString(),results},null,2)) }
  }
}
console.log('Actual Lively frames, pause clock, resumed clock and volume verified; test wallpaper stopped.')
