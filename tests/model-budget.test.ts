import { it, expect, vi } from 'vitest'
import { mkdtempSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { consumeChat } from '../packages/ai/chat.ts'
import { LocalAIService } from '../packages/ai/service.ts'
import { InferenceResources } from '../packages/ai/resources.ts'
import { LocalModelRuntime } from '../packages/integrations/local-model.ts'
import { managedModel } from '../packages/contracts/models.ts'
import { aiChatRequestSchema } from '../packages/contracts/assistant.ts'
import { compactionBudget } from '../packages/contracts/model-budget.ts'
import { piProvider } from '../packages/agent/provider.ts'
import { consumeCompletions } from '../packages/ai/remote-chat.ts'
import { isContextOverflow } from '@earendil-works/pi-ai'

it('keeps partial text and usage while withholding every tool from a length-limited Ollama response', async () => {
  const raw=JSON.stringify({message:{content:'已经写到这里',tool_calls:[{function:{name:'write',arguments:{path:'unsafe.txt'}}}]},done:true,done_reason:'length',eval_count:32768,prompt_eval_count:60000})
  let text='';const result=await consumeChat(new Blob([raw]).stream(),v=>text+=v,new AbortController().signal)
  expect(text).toBe('已经写到这里');expect(result).toMatchObject({stopReason:'length',calls:[],outputTokens:32768,inputTokens:60000})
})
it('passes the model output budget to Pi without a hidden 4K clamp or executable truncated tools', async () => {
  let budget=0
  const provider=piProvider(async request=>{budget=request.maxTokens;return{text:'partial',calls:[{id:'never',name:'write',arguments:{path:'never'}}],inputTokens:40000,outputTokens:32768,stopReason:'length'}})
  const model={id:'budget',maxTokens:32768,contextWindow:131072,api:'fixture',provider:'fixture'} as any
  const result=await provider(model,{messages:[]}).result()
  expect(budget).toBe(32768);expect(result.stopReason).toBe('length');expect(result.content).toEqual([{type:'text',text:'partial'}]);expect(result.usage.output).toBe(32768)
  const c=compactionBudget(model.contextWindow,model.maxTokens)
  expect(c.reserveTokens).toBeGreaterThanOrEqual(model.maxTokens);expect(c.keepRecentTokens+c.reserveTokens).toBeLessThan(model.contextWindow)
  expect(aiChatRequestSchema.safeParse({messages:[],tools:[],maxTokens:32768}).success).toBe(true)
})
it('keeps the managed model ready after reaching output budget and accepts the next request', async () => {
  const root=mkdtempSync(join(tmpdir(),'too-budget-')),runtime=new LocalModelRuntime(root)
  vi.spyOn(runtime,'start').mockResolvedValue();vi.spyOn(runtime,'status').mockResolvedValue({ready:true,model:undefined});vi.spyOn(runtime,'stop').mockResolvedValue()
  const ai=new LocalAIService(root,runtime,new InferenceResources(),()=>{},()=>{})
  vi.spyOn(ai.installation,'ensure').mockResolvedValue();vi.spyOn(ai.installation,'ready').mockReturnValue(true)
  let requests=0
  vi.stubGlobal('fetch',vi.fn(async(_url,options)=>{
    const body=JSON.parse(options.body);expect(body.options.num_predict).toBe(managedModel.maxTokens);expect(body.options.num_ctx).toBe(managedModel.contextWindow)
    return new Response(JSON.stringify({message:{content:'ok'},done:true,done_reason:requests++===0?'length':'stop',eval_count:100}))
  }))
  try {
    const input={messages:[{role:'user' as const,content:'test'}],tools:[],maxTokens:managedModel.maxTokens}
    expect((await ai.chat(input,new AbortController().signal,()=>{})).stopReason).toBe('length');expect(ai.snapshot().state).toBe('ready')
    expect((await ai.chat(input,new AbortController().signal,()=>{})).text).toBe('ok');expect(ai.snapshot().state).toBe('ready')
  } finally {await ai.close();vi.unstubAllGlobals();vi.restoreAllMocks();rmSync(root,{recursive:true,force:true})}
})
it('accepts NDJSON and SSE protocol overhead above 2MiB while enforcing actual content size', async () => {
  const signal=new AbortController().signal
  const line=JSON.stringify({metadata:'m'.repeat(200),message:{content:'x'}})+'\n'
  const local=await consumeChat(new Blob([line.repeat(12000),'\n{"done":true,"eval_count":12000}']).stream(),()=>{},signal)
  expect(local.text.length).toBe(12000)
  const event='data: '+JSON.stringify({metadata:'m'.repeat(200),choices:[{index:0,delta:{content:'x'}}]})+'\n\n'
  const remote=await consumeCompletions(new Blob([event.repeat(12000),'data: {"choices":[{"index":0,"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n']).stream(),()=>{},signal)
  expect(remote.text.length).toBe(12000)
  await expect(consumeChat(new Blob([JSON.stringify({message:{content:'x'.repeat(2*1024*1024+1)},done:true})]).stream(),()=>{},signal)).rejects.toThrow('正文超过')
})
it('exposes capacity rejection to Pi overflow recovery without classifying arbitrary errors as capacity', async () => {
  const model={id:'budget',maxTokens:32768,contextWindow:131072,api:'fixture',provider:'fixture'} as any
  const provider=piProvider(async()=>{throw new Error('会话超过本地上下文容量，请压缩上下文后继续')})
  expect(isContextOverflow(await provider(model,{messages:[]}).result(),131072)).toBe(true)
  const failed=piProvider(async()=>{throw new Error('模型连接失败')})
  expect(isContextOverflow(await failed(model,{messages:[]}).result(),131072)).toBe(false)
})
