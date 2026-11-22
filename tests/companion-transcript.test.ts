import {expect,it} from 'vitest'
import type {AssistantMessage,AssistantStep} from '../packages/contracts/assistant.ts'
import {companionTranscript} from '../apps/desktop/renderer/src/companion-transcript.ts'
const message=(id:string,taskId?:string):AssistantMessage=>({id,taskId,role:'user',text:id,timestamp:0})
const step=(id:string,taskId:string):AssistantStep=>({id,taskId,sessionId:'session',tool:'game_launch',state:'completed',label:id})
const ids=(items:ReturnType<typeof companionTranscript>)=>items.map(i=>i.kind==='message'?i.message.id:i.step.id)
it('keeps an earlier action receipt before the next optimistic user bubble',()=>{
 expect(ids(companionTranscript([message('old-user','old'),message('old-answer','old'),message('new-user')],[step('old-receipt','old')],'old'))).toEqual(['old-user','old-answer','old-receipt','new-user'])
})
it('preserves message order, groups each turn once, and includes a current receipt while text is arriving',()=>{
 expect(ids(companionTranscript([message('user','a'),message('announcement','a'),message('next','b')],[step('action','a'),step('lookup','b')],'b'))).toEqual(['user','announcement','action','next','lookup'])
 expect(ids(companionTranscript([],[step('current','b')],'b'))).toEqual(['current'])
})
