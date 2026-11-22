import { it, expect } from 'vitest'
import { mkdtempSync, rmSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { AgentService } from '../packages/agent/service.ts'
import { terminalText } from '../packages/contracts/terminal-text.ts'
import type { AIChatRequest, AssistantTask } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import type { Snapshot } from '../packages/contracts/index.ts'

it('renders ANSI and OSC as plain historical terminal text without destroying Unicode or line breaks', () => {
  expect(terminalText('\x1b[32;1m系统\x1b[0m\r\n\x1b]8;;https://example.org\x07链接\x1b]8;;\x1b\\\n')).toBe('系统\n链接\n')
  expect(terminalText('write [1,2] $x <script>\t中文')).toBe('write [1,2] $x <script>\t中文')
})
it('retries a failed Pi turn with receipts and frozen tools, preserving drafts/history and preventing duplicate or stale retries', async () => {
  const root=mkdtempSync(join(tmpdir(),'too-retry-')), requests:AIChatRequest[]=[]
  let recovering=false
  const ai={chat:async (request:AIChatRequest)=>{
    requests.push(request)
    if(recovering)return {text:'已根据保存的回执继续完成。',calls:[],inputTokens:100,outputTokens:10}
    if(requests.length===1)return {text:'先保存文件。',calls:[{id:randomUUID(),name:'write',arguments:{path:'proof.txt',content:'只写一次'}}],inputTokens:100,outputTokens:10}
    throw new Error('连接中断')
  }} as unknown as LocalAIService
  const service=new AgentService(root,{node:resolve('.runtime/node/node.exe'),host:resolve('out/main/agent-host.js')},ai,{snapshot:()=>({}) as Snapshot,request:async()=>({ok:true})},()=>{},()=>{})
  const wait=async(task:AssistantTask)=>{for(let n=0;n<500;n++){const current=service.store.task(task.id)!;if(['failed','completed'].includes(current.phase))return current;await new Promise(r=>setTimeout(r,20))}throw Error('retry check timeout')}
  try{
    const session=service.store.create(), other=service.store.create()
    const source=await service.command({type:'assistant.submit',sessionId:session.id,requestId:randomUUID(),text:'保存一个验证文件，然后告诉我结果。',tools:['write'],desktopReference:false}) as AssistantTask
    expect((await wait(source)).phase).toBe('failed')
    const command={type:'assistant.retry' as const,sessionId:session.id,taskId:source.id,requestId:randomUUID()}
    await expect(service.command({...command,sessionId:other.id})).rejects.toThrow('原任务')
    const project=await service.workspaces.create('重试范围验证','managed')
    if(!project)throw new Error('Managed workspace creation failed')
    service.store.assign(session.id,project.id)
    await expect(service.command(command)).rejects.toThrow('工作区范围已改变')
    service.store.assign(session.id,null)
    recovering=true
    const retry=await service.command(command) as AssistantTask
    expect(retry.retryOf).toBe(source.id);expect(retry.tools).toEqual(['write']);expect(retry.model).toEqual(source.model)
    expect((await wait(retry)).phase).toBe('completed')
    expect((await service.command(command) as AssistantTask).id).toBe(retry.id)
    await expect(service.command({...command,requestId:randomUUID()})).rejects.toThrow('最后一项')
    expect(service.store.steps(session.id).filter(step=>step.tool==='write')).toHaveLength(1)
    expect(requests.at(-1)!.messages.some(message=>message.role==='tool'&&message.toolName==='write')).toBe(true)
    expect(readFileSync(join(root,'workspaces',session.id,'proof.txt'),'utf8')).toBe('只写一次')
    const regenerated=await service.command({...command,taskId:retry.id,requestId:randomUUID()}) as AssistantTask
    expect((await wait(regenerated)).phase).toBe('completed');expect(regenerated.retryOf).toBe(retry.id)
    expect(requests.at(-1)!.messages.at(-1)!.content).toContain('重新检查')
    expect(service.store.steps(session.id).filter(step=>step.tool==='write')).toHaveLength(1)
  }finally{await service.close();rmSync(root,{recursive:true,force:true})}
},20000)
