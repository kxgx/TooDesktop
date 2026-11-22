// Run with the development app closed; uses isolated test data and the installed local model.
import {AgentClient} from '../packages/agent/client.ts'
import {LocalModelRuntime} from '../packages/integrations/local-model.ts'
import {LocalAIService} from '../packages/ai/service.ts'
import {InferenceResources} from '../packages/ai/resources.ts'
import {managedModel} from '../packages/contracts/models.ts'
import {toolDefinitions} from '../packages/agent/tools.ts'
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {randomUUID} from 'node:crypto'
import assert from 'node:assert/strict'
const root=resolve(import.meta.dirname,'..'),dir=join(root,'.data',`budget-pi-live-${Date.now()}`);mkdirSync(dir)
const {protocol,baseUrl,hasKey,...choice}=managedModel
const runtime=new LocalModelRuntime(root),records=[],modelCalls=[],toolCalls=[],phases=[]
const ai=new LocalAIService(join(dir,'ai'),runtime,new InferenceResources(),()=>{},(level,message,details)=>records.push({level,message,details}))
const client=new AgentClient(dir,{node:join(root,'.runtime/node/node.exe'),host:join(root,'out/main/agent-host.js')})
const controller=new AbortController(),timer=setTimeout(()=>controller.abort(),900000)
let compaction=false
client.onMessage=m=>{
  if(m.type==='phase'){phases.push(m.data);console.log('phase '+m.data)}
  if(m.type==='model')void(async()=>{
    const start=Date.now()
    try{const r=await ai.chat(m.data,controller.signal,t=>client.send({id:m.id,type:'delta',data:t}));modelCalls.push({input:r.inputTokens,output:r.outputTokens,stop:r.stopReason||'stop',max:m.data.maxTokens,seconds:(Date.now()-start)/1000});console.log(JSON.stringify(modelCalls.at(-1)));client.send({id:m.id,type:'reply',data:r})}
    catch(e){client.send({id:m.id,type:'reply',error:String(e)})}
  })()
  if(m.type==='tool')void(async()=>{
    try{assert(['write','read','edit'].includes(m.data.name));toolDefinitions[m.data.name].schema.parse(m.data.args);const r=await client.request('native-tool',m.sessionId,{name:m.data.name,args:m.data.args},m.taskId);toolCalls.push(m.data.name);client.send({id:m.id,type:'reply',data:r})}
    catch(e){client.send({id:m.id,type:'reply',error:String(e)})}
  })()
}
try{
  const id=randomUUID()
  const messages=await client.request('run',id,{text:'这是输出分段测试。请逐行列出从1到80的整数，每行严格写成“编号 N：通过”，N从1递增到80。必须逐行写全，不解释、不省略、不写代码。',tools:[],cwd:dir,model:{...choice,maxTokens:256}},randomUUID())
  assert(phases.includes('continuing'),'Real model did not exercise continuation');assert(messages.at(-1).text.includes('80'));assert(modelCalls.some(c=>c.stop==='length'));assert.equal(ai.snapshot().state,'ready')
  const continuedText=messages.filter(m=>m.role==='assistant').map(m=>m.text).join('\n')
  for(let n=1;n<=80;n++)assert(new RegExp(`编号\\s*${n}：通过`).test(continuedText),`Continuation skipped or left item ${n} incomplete`)
  if(!process.argv.includes('--continuation-only')){
  const task=await client.request('run',randomUUID(),{text:'请依次使用write创建 budget-proof.txt，内容为 ALPHA=7；用read读取核对；用edit精确替换为 ALPHA=9；最后再次read核对。全部成功后回复验证通过。',tools:['write','read','edit'],cwd:dir,model:choice},randomUUID())
  assert.equal(readFileSync(join(dir,'budget-proof.txt'),'utf8').trim(),'ALPHA=9');for(const t of ['write','read','edit'])assert(toolCalls.includes(t));assert.equal(toolCalls.filter(t=>t==='write').length,1);assert.equal(toolCalls.filter(t=>t==='edit').length,1)
  const compactId=randomUUID(),entries=[{type:'session',version:3,id:compactId,cwd:dir,timestamp:new Date().toISOString()}]
  const secrets=['maple-5731','quartz-2068','linen-9147','birch-3802'];let parentId=null
  for(let part=0;part<4;part++){
    const content=Array.from({length:1000},(_,n)=>`Record ${part}-${n}: sector=${n%71}; weight=${(n*17)%997}; code=ordinary; status=checked.`).join('\n')+`\nMARKER ${part}: secret=${secrets[part]}`
    const id=randomUUID();entries.push({type:'message',id,parentId,timestamp:new Date().toISOString(),message:{role:'user',content:[{type:'text',text:content}],timestamp:Date.now()}});parentId=id
    const replyId=randomUUID();entries.push({type:'message',id:replyId,parentId,timestamp:new Date().toISOString(),message:{role:'assistant',content:[{type:'text',text:'已记录本段资料。'}],timestamp:Date.now(),api:'toodesktop-ipc',provider:'toodesktop-local',model:managedModel.model,stopReason:'stop',usage:{input:10000,output:10,cacheRead:0,cacheWrite:0,totalTokens:10010,cost:{input:0,output:0,cacheRead:0,cacheWrite:0,total:0}}}});parentId=replyId
  }
  await client.request('control',compactId,{action:'import',value:entries.map(e=>JSON.stringify(e)).join('\n')})
  await client.request('run',compactId,{text:'/compact',operation:{kind:'compact',text:'逐字保留所有 MARKER 的编号及其 secret，其余普通 Record 无需保留。'},tools:[],cwd:dir,model:choice},randomUUID())
  const info=await client.request('control',compactId,{action:'info'});assert(info.entries.some(e=>e.type==='compaction'))
  const after=await client.request('run',compactId,{text:'按编号0、1、2、3顺序列出之前资料中所有MARKER的secret，只列出四个原始值。',tools:[],cwd:dir,model:choice},randomUUID())
  assert(secrets.every(s=>after.at(-1).text.includes(s)),'Compaction lost required markers')
  compaction=true
  }
  writeFileSync(join(dir,'result.json'),JSON.stringify({actualModel:true,actualPi:true,model:managedModel,continuation:true,completeItems:80,compaction,markersAfterCompaction:compaction?4:0,toolCalls,modelCalls,phases,records},null,2));console.log('PI_LIVE_RESULT '+join(dir,'result.json'))
}finally{clearTimeout(timer);await client.close();await ai.close()}
