import { spawn } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

// Pass a directory of explicitly supplied local JPG/PNG/MP4 review media.
const root=fileURLToPath(new URL('../',import.meta.url)), media=process.argv[2]
if (!media) throw new Error('Usage: node scripts/studio-review.mjs <review-media-directory>')
const data=join(root,'.data',`studio-review-${Date.now()}`)
mkdirSync(data,{recursive:true})
const child=spawn(join(root,'node_modules/electron/dist/electron.exe'),[root,'--studio-review'],{cwd:root,windowsHide:true,env:{...process.env,TOO_DATA_DIR:data,TOO_STUDIO_REVIEW_MEDIA:resolve(media)},stdio:'inherit'})
const timer=setTimeout(()=>{child.kill();process.exitCode=1},60000)
const code=await new Promise(resolve=>child.once('exit',resolve));clearTimeout(timer)
if(code!==0)throw new Error(`Studio review exited ${code}`)
JSON.parse(readFileSync(join(data,'studio-review.json'),'utf8'))
console.log(`Studio visual comparison ready: ${data}`)
