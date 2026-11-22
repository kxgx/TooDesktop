// Run with the development app closed; uses isolated test data and the installed local model.
import {LocalModelRuntime} from '../packages/integrations/local-model.ts'
import {LocalAIService} from '../packages/ai/service.ts'
import {InferenceResources} from '../packages/ai/resources.ts'
import {managedModel} from '../packages/contracts/models.ts'
import {mkdirSync,writeFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {execFile} from 'node:child_process'
import {promisify} from 'node:util'
import assert from 'node:assert/strict'
const root=resolve(import.meta.dirname,'..'),dir=join(root,'.data',`budget-live-${Date.now()}`);mkdirSync(dir)
const runtime=new LocalModelRuntime(root), records=[],gpu=[],execute=promisify(execFile)
const ai=new LocalAIService(join(dir,'ai'),runtime,new InferenceResources(),()=>{},(level,message,details)=>{records.push({level,message,details})})
let sampling=false
const timer=setInterval(async()=>{if(sampling)return;sampling=true;try{const r=await execute('nvidia-smi',['--query-gpu=memory.used,utilization.gpu','--format=csv,noheader,nounits'],{windowsHide:true,timeout:4000});gpu.push({at:Date.now(),value:r.stdout.trim()})}catch{}finally{sampling=false}},2000)
const results=[]
async function run(name,messages,maxTokens=managedModel.maxTokens){
  let chars=0,first=0,last=Date.now();const start=Date.now();console.log(JSON.stringify({stage:name,event:'start'}))
  const result=await ai.chat({messages,tools:[],maxTokens},AbortSignal.timeout(1200000),text=>{chars+=text.length;first||=Date.now();if(Date.now()-last>20000){last=Date.now();console.log(JSON.stringify({stage:name,chars,elapsedSeconds:(last-start)/1000}))}})
  const record={name,seconds:(Date.now()-start)/1000,firstTokenSeconds:(first-start)/1000,inputTokens:result.inputTokens,outputTokens:result.outputTokens,stop:result.stopReason||'stop',chars,ready:ai.snapshot().state}
  results.push(record);writeFileSync(join(dir,name+'.txt'),result.text);writeFileSync(join(dir,'result.json'),JSON.stringify({model:managedModel,results,records,gpu},null,2));console.log(JSON.stringify(record));return result
}
try {
  if(!process.argv.includes('--output-only')) {
  const lines=Array.from({length:3600},(_,i)=>`Record ${String(i).padStart(5,'0')}: sector=${i%71}; weight=${(i*17)%997}; code=ordinary; status=checked.`)
  lines[11]='MARKER ALPHA: secret=cedar-8472.';lines[1800]='MARKER BETA: secret=opal-3916.';lines[3590]='MARKER GAMMA: secret=river-6209.'
  const answer=await run('long-context',[{role:'system',content:'Extract exact requested values from supplied records. Return only the three secret strings in order.'},{role:'user',content:lines.join('\n')+'\nReturn secrets for MARKER ALPHA, BETA, GAMMA.'}],256)
  assert(['cedar-8472','opal-3916','river-6209'].every(s=>answer.text.includes(s)));assert(answer.inputTokens>32768)
  }
  const long=await run('long-output',[{role:'system',content:'You produce complete test data without abbreviating. Never use loops, ellipses, markdown fences or explanations. Write every required line.'},{role:'user',content:'Generate exactly 1500 SQL INSERT statements numbered 1 through 1500 inclusive, one statement per line, following this format: INSERT INTO checks (id, label, state) VALUES (1, \'case_0001\', \'pending\'); Increment id and the four-digit label each line. Output all 1500 statements literally, do not replace any with a generator or an abbreviation.'}])
  assert(long.outputTokens>=Math.min(managedModel.maxTokens,32768),'Model did not exercise the configured long-output budget');assert.equal(ai.snapshot().state,'ready')
  const short=await run('recovery',[{role:'user',content:'只回复 READY'}],32);assert(short.text.includes('READY'))
  console.log('LIVE_BUDGET_RESULT '+join(dir,'result.json'))
}finally{clearInterval(timer);await ai.close()}
