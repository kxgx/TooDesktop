import { readFileSync, writeFileSync } from 'node:fs'
import { deflateSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { LocalModelRuntime, localJson, MODEL, MODEL_ENDPOINT, MODEL_CONTEXT } from '../packages/integrations/local-model.ts'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const runtime = new LocalModelRuntime(root)
const execute = promisify(execFile)
const memory = []
let sampling = false
const sample = async () => {
  if (sampling) return
  sampling = true
  try {
    const result = await execute('nvidia-smi.exe', ['--query-gpu=memory.used,utilization.gpu', '--format=csv,noheader,nounits'], { windowsHide:true, timeout:3000 })
    const [memoryMiB, utilization] = result.stdout.trim().split(',').map(Number)
    memory.push({ timestamp:Date.now(), memoryMiB, utilization })
  } catch {} finally { sampling=false }
}
function pngFixture() {
  const width=384, height=256, rows=Buffer.alloc((width*3+1)*height)
  for(let y=0;y<height;y++) for(let x=0;x<width;x++) {
    const i=y*(width*3+1)+1+x*3
    const red=(x-105)**2+(y-128)**2<60**2
    const blue=x>=224&&x<324&&y>=78&&y<178
    rows[i]=blue?30:255; rows[i+1]=red?30:blue?80:255; rows[i+2]=red?30:255
  }
  function chunk(type,data) {
    const payload=Buffer.concat([Buffer.from(type),data]); let crc=0xffffffff
    for(const byte of payload) { crc^=byte; for(let j=0;j<8;j++) crc=(crc>>>1)^((crc&1)?0xedb88320:0) }
    const length=Buffer.alloc(4); length.writeUInt32BE(data.length)
    const checksum=Buffer.alloc(4); checksum.writeUInt32BE((crc^0xffffffff)>>>0)
    return Buffer.concat([length,payload,checksum])
  }
  const header=Buffer.alloc(13); header.writeUInt32BE(width,0); header.writeUInt32BE(height,4); header[8]=8; header[9]=2
  return Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk('IHDR',header),chunk('IDAT',deflateSync(rows)),chunk('IEND',Buffer.alloc(0))])
}
let timer
try {
  await runtime.start()
  await runtime.status()
  timer=setInterval(sample,1000)
  const options={num_ctx:MODEL_CONTEXT,num_predict:512,temperature:0.7,top_p:0.8,top_k:20,repeat_penalty:1,presence_penalty:1.5}
  await localJson(MODEL_ENDPOINT,'/api/chat',{model:MODEL,messages:[{role:'user',content:'请回复：已准备好。'}],think:false,stream:false,options},undefined,300000)
  const warm=await localJson(MODEL_ENDPOINT,'/api/chat',{model:MODEL,messages:[{role:'user',content:'请用150到200个汉字，分三个简短段落说明Windows桌面壁纸事件在正常结束、超时和程序崩溃时应如何恢复输入、图标和窗口状态。只解释原则，不写代码。'}],think:false,stream:false,options},undefined,300000)
  if(!warm.message.content.trim()) throw new Error('Warm response was empty')
  console.log(JSON.stringify({stage:'warm',tokens:warm.eval_count,tokensPerSecond:warm.eval_count/(warm.eval_duration/1e9),totalSeconds:warm.total_duration/1e9}))
  const fixture=pngFixture()
  writeFileSync(join(root,'.data','model-vision-fixture.png'),fixture)
  const vision=await localJson(MODEL_ENDPOINT,'/api/chat',{model:MODEL,messages:[{role:'user',content:'Identify the color of the circle and the color of the square in the image. Return JSON with keys circle and square, using lowercase English color names.',images:[fixture.toString('base64')]}],format:{type:'object',properties:{circle:{type:'string'},square:{type:'string'}},required:['circle','square']},think:false,stream:false,options},undefined,300000)
  const colors=JSON.parse(vision.message.content)
  if(colors.circle!=='red'||colors.square!=='blue') throw new Error(`Vision fixture failed: ${JSON.stringify(colors)}`)
  await sample()
  const prior=JSON.parse(readFileSync(join(root,'.data','model-verification.json'),'utf8'))
  const result={...prior,profiledAt:new Date().toISOString(),closedOutboundProxyTest:process.env.HTTPS_PROXY==='http://127.0.0.1:1',warm:{text:warm.message.content,tokens:warm.eval_count,promptTokens:warm.prompt_eval_count,tokensPerSecond:warm.eval_count/(warm.eval_duration/1e9),totalSeconds:warm.total_duration/1e9},vision:{result:colors,totalSeconds:vision.total_duration/1e9},observedPeakGpuMemoryMiB:memory.length?Math.max(...memory.map(x=>x.memoryMiB)):null,gpuSamples:memory}
  delete result.outboundProxyTest
  writeFileSync(join(root,'.data','model-verification.json'),JSON.stringify(result,null,2))
  console.log(JSON.stringify({vision:result.vision,observedPeakGpuMemoryMiB:result.observedPeakGpuMemoryMiB,warm:result.warm}))
} finally {clearInterval(timer);await runtime.stop()}
