import { spawn } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve, join } from 'node:path'
const root=resolve(import.meta.dirname,'..'),data=join(root,'.data',`desktop-check-${Date.now()}`)
const graphics=process.argv.includes('--graphics')
const flow=process.argv.includes('--flow')
const interaction=process.argv.includes('--interaction')
const loading=process.argv.includes('--loading')
const art=process.argv.includes('--art')
const scope=loading?'loading':interaction?'interaction':flow?'flow':graphics?'graphics':art?'art':null
const resultFile=loading?'loading-result.json':interaction?'interaction-result.json':flow?'wardrobe-flow-result.json':graphics?'graphics-result.json':art?'art-result.json':'desktop-result.json'
mkdirSync(data,{recursive:true})
// A fresh data folder would open the full-window first-run setup over every page; checks start as already set up.
mkdirSync(join(data,'tuling'),{recursive:true})
writeFileSync(join(data,'tuling','settings.json'),JSON.stringify({version:1,mode:'local',modelId:'local',useWake:true,wakeWords:['图零零','你好图零零'],speak:true,setupDone:true}))
const child=spawn(join(root,'node_modules/electron/dist/electron.exe'),[root,'--desktop-check'],{cwd:root,windowsHide:true,env:{...process.env,TOO_DATA_DIR:data,...(scope?{TOO_WARDROBE_CHECK_SCOPE:scope}:{})},stdio:'inherit'})
// Includes decoding and spatially switching through the visible wardrobe collection, plus the existing desktop checks.
const timer=setTimeout(()=>{child.kill();console.error('Desktop check timed out')},300000)
const code=await new Promise(r=>child.once('exit',r));clearTimeout(timer)
console.log(data)
if(code!==0)throw Error('Desktop check failed: '+code)
console.log(readFileSync(join(data,resultFile),'utf8'))
