import {spawn} from 'node:child_process'
import {mkdirSync,readFileSync} from 'node:fs'
import {resolve,join} from 'node:path'
const root=resolve(import.meta.dirname,'..'),data=join(root,'.data',`video-check-${Date.now()}`);mkdirSync(data,{recursive:true})
const child=spawn(join(root,'node_modules/electron/dist/electron.exe'),[root,'--video-check'],{cwd:root,windowsHide:true,env:{...process.env,TOO_DATA_DIR:data,...(process.argv.includes('--surface')?{TOO_VIDEO_CHECK_SCOPE:'surface'}:{})},stdio:'inherit'})
const timer=setTimeout(()=>{child.kill();process.exitCode=1},60000)
const code=await new Promise(r=>child.once('exit',r));clearTimeout(timer);if(code!==0)throw Error(`Video check exited ${code}`)
console.log(JSON.parse(readFileSync(join(data,'video-result.json'),'utf8')).checks);console.log(`Evidence: ${data}`)
