import type { AssistantMessage, AssistantStep } from '../../../../packages/contracts/assistant.ts'

/** Stable chronology for streamed messages and durable tool receipts. Old steps
 * without timestamps stay after their own turn rather than moving to the end. */
export function assistantTimeline(messages: AssistantMessage[], steps: AssistantStep[]) {
  const messageItems = messages.map((message, index) => ({ kind: 'message' as const, id: message.id, message, time: message.timestamp, tie: index * 2 }))
  const stepItems = steps.map((step, index) => ({ kind: 'step' as const, id: step.id, step, time: step.startedAt ? Date.parse(step.startedAt) : Math.max(0, ...messages.filter(message => message.taskId === step.taskId).map(message => message.timestamp)) + 0.5, tie: index * 2 + 1 }))
  return [...messageItems, ...stepItems].sort((left, right) => left.time - right.time || left.tie - right.tie)
}

/** Presentation grouping never rewrites the durable receipt order or call IDs. */
export function assistantPresentation(messages: AssistantMessage[], steps: AssistantStep[]) {
  const timeline = assistantTimeline(messages, steps).filter(entry => entry.kind !== 'step' || entry.step.tool !== 'task_plan' || entry.step.state !== 'completed' || !steps.some(step => step.tool === 'task_plan' && step.taskId === entry.step.taskId && step.state === 'completed' && (step.startedAt || '') > (entry.step.startedAt || '')))
  type Group = { kind: 'activity'; id: string; steps: AssistantStep[] }
  const result: (typeof timeline[number] | Group)[] = []
  for (const entry of timeline) {
    const last = result.at(-1)
    if (entry.kind === 'step' && isQuietReceipt(entry.step)) {
      if (last?.kind === 'activity' && last.steps[0].taskId === entry.step.taskId) last.steps.push(entry.step)
      else result.push({ kind: 'activity', id: entry.id, steps: [entry.step] })
    } else result.push(entry)
  }
  return result
}

function isQuietReceipt(step: AssistantStep) {
  if (step.state !== 'completed') return false
  if (['files_list', 'file_read'].includes(step.tool)) return true
  const payload = step.result?.payload
  return (step.tool === 'ask_user' && payload?.kind === 'question' && !!payload.answer)
    || (step.tool === 'task_plan' && payload?.kind === 'plan' && payload.steps.length > 0 && payload.steps.every(item => item.state === 'completed'))
}

/** Only a finished, uninterrupted file-producing block can be laid out as
 * activity → answer → artifacts. Never cross a user message, error or other tool.
 * Durable receipts and their order in the expanded activity stay untouched. */
export function assistantConversation(messages: AssistantMessage[], steps: AssistantStep[], completedTasks: string[]) {
  const entries = assistantPresentation(messages, steps)
  const result: (typeof entries[number] & { artifacts?: AssistantStep[] })[] = []
  for (const entry of entries) {
    if (entry.kind !== 'message' || entry.message.role !== 'assistant' || !entry.message.taskId || !completedTasks.includes(entry.message.taskId)) { result.push(entry); continue }
    const taskId = entry.message.taskId
    let start = result.length
    while (start > 0) {
      const prior = result[start - 1]
      const belongs = prior.kind === 'activity' ? prior.steps.every(step => step.taskId === taskId)
        : prior.kind === 'step' && prior.step.taskId === taskId && prior.step.state === 'completed' && prior.step.tool === 'file_write' && prior.step.result?.payload?.kind === 'files'
      if (!belongs) break
      start--
    }
    const block = result.slice(start)
    if (!block.some(item => item.kind === 'step')) { result.push(entry); continue }
    const activity = block.flatMap(item => item.kind === 'activity' ? item.steps : [])
    result.splice(start)
    if (activity.length) result.push({ kind: 'activity', id: activity[0].id, steps: activity })
    result.push({ ...entry, artifacts: block.flatMap(item => item.kind === 'step' ? [item.step] : []) })
  }
  return result
}

export function activityLabel(steps: AssistantStep[]) {
  const read = new Set(steps.filter(step => step.tool === 'file_read').flatMap(step => step.result?.payload?.kind === 'files' ? step.result.payload.files.map(file => file.id) : []))
  const plan = steps.findLast(step => step.result?.payload?.kind === 'plan')?.result?.payload
  const labels = [read.size ? `已阅读 ${read.size} 份资料` : steps.some(step => ['file_read', 'files_list'].includes(step.tool)) ? '已查看工作文件' : '', steps.some(step => step.tool === 'ask_user') ? '已收到回答' : '', plan?.kind === 'plan' ? `完成 ${plan.steps.length} 个步骤` : '']
  return labels.filter(Boolean).join(' · ')
}
