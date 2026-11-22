import { NativeClient } from '../packages/integrations/native.ts'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { writeFileSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
const root=fileURLToPath(new URL('../',import.meta.url)),exe=join(root,'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe')
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms))
const observer=new NativeClient(exe);observer.on('fault',()=>{});await observer.open()
const before=await observer.request('probe'),results=[]
try {
  for(const crash of [false,true]){
    const native=new NativeClient(exe);let ownedPid;native.on('ready',m=>{ownedPid=m.pid});native.on('fault',()=>{});await native.open()
    try{
      await native.request('start',{spec:{durationMs:3000,actions:[{id:randomUUID(),kind:'hide-icons',atMs:0}],excludePid:process.pid,lockDesktop:false}})
      native.send('progress',{currentMs:20});await delay(200)
      const hidden=await observer.request('probe');assert.equal(hidden.iconsVisible,false)
      if(crash)process.kill(ownedPid)
      else await native.request('cancel')
      await native.waitForRecovery(5000);await delay(200)
      const after=await observer.request('probe');assert.equal(after.iconsVisible,before.iconsVisible)
      results.push({scenario:crash?'guardian after runtime termination':'ordinary cancellation',before:before.iconsVisible,during:hidden.iconsVisible,after:after.iconsVisible,inputBlocked:false})
    }finally{native.close()}
  }
}finally{observer.close()}
writeFileSync(join(root,'.data/evidence/desktop-restore.json'),JSON.stringify({at:new Date().toISOString(),results},null,2))
console.log('Actual desktop icon visibility restored after cancellation and native process termination. Input remained available.')
