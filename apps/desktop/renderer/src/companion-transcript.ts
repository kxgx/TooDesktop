import type {AssistantMessage,AssistantStep} from '../../../../packages/contracts/assistant.ts'

export type CompanionChatItem={kind:'message';message:AssistantMessage}|{kind:'step';step:AssistantStep}
// Keep receipts with their own turn. Appending every receipt below the entire
// transcript makes an old action appear after a newly submitted user message.
export function companionTranscript(messages:AssistantMessage[],steps:AssistantStep[],currentTaskId?:string):CompanionChatItem[]{
 const items:CompanionChatItem[]=[],visible=steps.slice(-3),emitted=new Set<string>()
 const receipts=(taskId?:string)=>{if(taskId)for(const step of visible)if(step.taskId===taskId&&!emitted.has(step.id)){emitted.add(step.id);items.push({kind:'step',step})}}
 for(const [index,message] of messages.entries()){
  items.push({kind:'message',message})
  if(messages[index+1]?.taskId!==message.taskId||index===messages.length-1)receipts(message.taskId)
 }
 receipts(currentTaskId)
 return items
}
