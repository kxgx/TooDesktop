import { it, expect } from 'vitest'
import { mkdtempSync, readFileSync, existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { AgentService } from '../packages/agent/service.ts'
import { defaultSettings } from '../packages/contracts/index.ts'
import type { AssistantSession, AIChatRequest, AIChatResult, AssistantView, AssistantTask } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import type { PiInfo, PiResources } from '../packages/contracts/pi.ts'
import { importedSession, validateNativePath } from '../packages/agent/pi-runtime.ts'

it('rejects paths outside the workspace and cyclic imported session graphs', () => {
  expect(()=>validateNativePath(resolve('.data'),{path:'../package.json'})).toThrow('工作区')
  const header={type:'session',version:3,id:randomUUID(),timestamp:new Date().toISOString(),cwd:'.'}
  expect(()=>importedSession(JSON.stringify(header)+'\n'+JSON.stringify({type:'message',id:'a',parentId:'a',timestamp:header.timestamp,message:{role:'user',content:'x'}}),header.id,'.')).toThrow('引用')
})

it('runs Pi tools, resources, shell cancellation, session tree and export through the actual host', async () => {
  const root=mkdtempSync(join(tmpdir(),'too-pi-capabilities-')),requests:AIChatRequest[]=[],paths={node:resolve('.runtime/node/node.exe'),host:resolve('out/main/agent-host.js')}
  let next:(request:AIChatRequest)=>AIChatResult=()=>({text:'已完成',calls:[],inputTokens:12,outputTokens:3})
  const ai={chat:async(request:AIChatRequest)=>{requests.push(request);return next(request)}} as unknown as LocalAIService
  const service=new AgentService(root,paths,ai,{snapshot:()=>({assets:[],displays:[],generationJobs:[],generationProjects:[],settings:defaultSettings}) as any,request:async()=>{throw Error('No desktop operations')}},()=>{},()=>{})
  const wait=async(task:AssistantTask)=>{const start=Date.now();while(!['completed','failed','cancelled'].includes(service.store.task(task.id)!.phase)){if(Date.now()-start>30000)throw Error('Pi check timeout');await new Promise(r=>setTimeout(r,20))}return service.store.task(task.id)!}
  try {
    const session=await service.command({type:'assistant.create'}) as AssistantSession
    let sequence=0
    const calls=[{name:'write',arguments:{path:'hello.txt',content:'alpha\nbeta\n'}},{name:'read',arguments:{path:'hello.txt'}},{name:'edit',arguments:{path:'hello.txt',edits:[{oldText:'beta',newText:'gamma'}]}},{name:'ls',arguments:{path:'.'}},{name:'powershell',arguments:{command:"Get-Content -LiteralPath './hello.txt'",timeout:10}}]
    next=()=>({text:sequence<calls.length?'执行工具':'完成',calls:sequence<calls.length?[{id:randomUUID(),...calls[sequence++]}]:[],inputTokens:12,outputTokens:3})
    const task=await service.command({type:'assistant.submit',sessionId:session.id,requestId:randomUUID(),text:'测试 Pi 文件与命令',tools:['write','read','edit','ls','powershell'],desktopReference:false}) as AssistantTask
    expect((await wait(task)).error).toBeUndefined()
    expect(service.store.steps(session.id).filter(step=>step.state!=='completed')).toEqual([])
    expect(readFileSync(join(root,'workspaces',session.id,'hello.txt'),'utf8')).toContain('gamma')
    const directory=await service.command({type:'assistant.pi.directory',sessionId:session.id,action:'list',path:''}) as {entries:{path:string}[]}
    expect(directory.entries.some(entry=>entry.path==='hello.txt')).toBe(true)
    await expect(service.command({type:'assistant.pi.directory',sessionId:session.id,action:'read',path:'../escape.txt'})).rejects.toThrow('相对路径')
    const view=await service.command({type:'assistant.open',sessionId:session.id}) as AssistantView
    expect(view.steps.filter(step=>step.state==='completed')).toHaveLength(5)
    expect(view.steps.at(-1)?.result?.text).toContain('gamma')
    const info=await service.command({type:'assistant.pi.info',sessionId:session.id}) as PiInfo
    expect(info.inputTokens).toBeGreaterThan(0)
    const clone=await service.command({type:'assistant.pi.clone',sessionId:session.id}) as AssistantSession
    expect((await service.command({type:'assistant.open',sessionId:clone.id}) as AssistantView).messages).toHaveLength(view.messages.length)
    await service.command({type:'assistant.pi.tree',sessionId:session.id,entryId:info.entries.find(e=>e.role==='user')!.id})
    expect((await service.command({type:'assistant.open',sessionId:session.id}) as AssistantView).messages).toHaveLength(1)
    const exported=await service.command({type:'assistant.pi.export',sessionId:clone.id,format:'jsonl'}) as {name:string}
    expect(existsSync(join(root,'exports',exported.name))).toBe(true)
    const imported=await service.command({type:'assistant.pi.import',name:'恢复.jsonl',text:readFileSync(join(root,'exports',exported.name),'utf8')}) as AssistantSession
    expect((await service.command({type:'assistant.open',sessionId:imported.id}) as AssistantView).messages).toHaveLength(view.messages.length)
    await service.command({type:'assistant.pi.resource.save',kind:'prompts',name:'greet',text:'请输出 $1',enabled:true})
    next=request=>({text:'模板已收到',calls:[],inputTokens:12,outputTokens:3})
    const template=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'/greet TEMPLATE_MARKER',tools:['read'],desktopReference:false}) as AssistantTask
    expect((await wait(template)).error).toBeUndefined()
    expect(requests.at(-1)?.messages.some(m=>m.content.includes('请输出 TEMPLATE_MARKER'))).toBe(true)
    await service.command({type:'assistant.pi.resource.save',kind:'skills',name:'check',text:'---\nname: check\ndescription: 验收技能\n---\nSKILL_MARKER',enabled:true})
    const skill=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'/skill:check',tools:['read'],desktopReference:false}) as AssistantTask
    expect((await wait(skill)).error).toBeUndefined()
    expect(requests.at(-1)?.messages.some(m=>m.content.includes('SKILL_MARKER'))).toBe(true)
    const resources=await service.command({type:'assistant.pi.resources'}) as PiResources
    expect(resources.items).toHaveLength(2)
    writeFileSync(join(root,'workspaces',clone.id,'icon.png'),readFileSync(resolve('resources/branding/icon-32.png')))
    let imageRead=false
    next=()=>({text:'图片已收到',calls:imageRead?[]:(imageRead=true,[{id:randomUUID(),name:'read',arguments:{path:'icon.png'}}]),inputTokens:12,outputTokens:3})
    const vision=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'读取图片',tools:['read'],desktopReference:false}) as AssistantTask
    expect((await wait(vision)).error).toBeUndefined()
    expect(requests.at(-1)?.messages.some(message=>!!message.images?.length)).toBe(true)
    await service.command({type:'assistant.pi.resource.save',kind:'extensions',name:'check-extension',enabled:true,text:`export default function(pi) { pi.registerTool({name:'check_extension',label:'扩展验收',description:'扩展验收工具',parameters:{type:'object',properties:{}},execute:async()=>({content:[{type:'text',text:'EXTENSION_MARKER'}],details:{}})}); pi.registerCommand('check-confirm',{description:'交互验收',handler:async(args,ctx)=>{const value=await ctx.ui.confirm('扩展确认','继续验收？');ctx.ui.notify(value?'CONFIRM_MARKER':'CANCEL_MARKER')}}) }`})
    let extensionCalled=false
    next=()=>({text:'扩展完成',calls:extensionCalled?[]:(extensionCalled=true,[{id:randomUUID(),name:'check_extension',arguments:{}}]),inputTokens:12,outputTokens:3})
    const extension=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'使用扩展',tools:['extension'],desktopReference:false}) as AssistantTask
    expect((await wait(extension)).error).toBeUndefined()
    expect(requests.at(-1)?.tools.map(tool=>tool.name)).toContain('check_extension')
    expect(service.store.steps(clone.id).filter(step=>step.taskId===extension.id&&step.state==='failed')).toEqual([])
    expect(service.store.steps(clone.id).some(step=>step.tool==='extension'&&step.result?.text.includes('EXTENSION_MARKER'))).toBe(true)
    const interactive=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'/check-confirm',tools:['extension'],desktopReference:false}) as AssistantTask
    const questionStart=Date.now();while(!service.store.questions(clone.id).some(q=>q.state==='pending')){if(Date.now()-questionStart>10000)throw Error('Extension question missing');await new Promise(r=>setTimeout(r,20))}
    const question=service.store.questions(clone.id).find(q=>q.state==='pending')!
    await service.command({type:'assistant.answer',sessionId:clone.id,questionId:question.id,text:'确认',requestId:randomUUID()})
    expect((await wait(interactive)).error).toBeUndefined()
    expect(service.store.steps(clone.id).some(step=>step.result?.text.includes('CONFIRM_MARKER'))).toBe(true)
    const html=await service.command({type:'assistant.pi.export',sessionId:clone.id,format:'html'}) as {name:string}
    expect(readFileSync(join(root,'exports',html.name),'utf8')).toContain('<html')
    next=()=>({text:'已记录资料。'.repeat(16000),calls:[],inputTokens:12,outputTokens:3})
    const longTurn=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'验收资料。'.repeat(1800),tools:[],desktopReference:false}) as AssistantTask
    expect((await wait(longTurn)).error).toBeUndefined()
    next=()=>({text:'已保留任务目标、完成的文件操作与待办。',calls:[],inputTokens:12,outputTokens:3})
    const compact=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'/compact',operation:{kind:'compact',text:''},tools:[],desktopReference:false}) as AssistantTask
    expect((await wait(compact)).error).toBeUndefined()
    expect((await service.command({type:'assistant.pi.info',sessionId:clone.id}) as PiInfo).entries.some(entry=>entry.type==='compaction')).toBe(true)
    const shell=await service.command({type:'assistant.submit',sessionId:clone.id,requestId:randomUUID(),text:'!Start-Sleep 30',operation:{kind:'shell',text:'Start-Sleep 30'},tools:['powershell'],desktopReference:false}) as AssistantTask
    const start=Date.now();while(!service.store.steps(clone.id).some(s=>s.taskId===shell.id&&s.state==='running')){if(service.overview().tasks.find(t=>t.id===shell.id)?.phase==='failed')throw Error('Shell start failed: '+service.overview().tasks.find(t=>t.id===shell.id)?.error);if(Date.now()-start>10000)throw Error('Shell not started');await new Promise(r=>setTimeout(r,20))}
    await service.command({type:'assistant.cancel',taskId:shell.id});expect((await wait(shell)).phase).toBe('cancelled')
  } finally {await service.close()}
},60000)
