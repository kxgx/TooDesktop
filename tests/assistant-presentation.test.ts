import { describe, it, expect } from 'vitest'
import { assistantConversation, assistantPresentation, assistantTimeline } from '../apps/desktop/renderer/src/assistant-timeline.ts'
import type { AssistantMessage, AssistantStep } from '../packages/contracts/assistant.ts'

const step = (id: string, tool: AssistantStep['tool'], time: number, taskId = 'task'): AssistantStep => ({ id, tool, taskId, sessionId: 'session', state: 'completed', label: tool, startedAt: new Date(time).toISOString() })
const message = (id: string, timestamp: number): AssistantMessage => ({ id, timestamp, taskId: 'task', role: 'assistant', text: id })

describe('assistant presentation', () => {
  it('groups adjacent successful reads without moving them across messages, tasks or errors', () => {
    const steps = [step('list', 'files_list', 10), step('read', 'file_read', 20), step('after-message', 'file_read', 40), step('other-task', 'file_read', 50, 'other'), { ...step('failure', 'file_read', 60), state: 'failed' as const }, step('last', 'file_read', 70)]
    const messages = [message('explanation', 30)]
    const before = structuredClone(steps)
    const groups = assistantPresentation(messages, steps)
    expect(groups.map(entry => entry.kind)).toEqual(['activity', 'message', 'activity', 'activity', 'step', 'activity'])
    expect(groups.flatMap(entry => entry.kind === 'activity' ? entry.steps.map(item => item.id) : [entry.id])).toEqual(assistantTimeline(messages, steps).map(entry => entry.id))
    expect(steps).toEqual(before)
  })
  it('keeps the latest successful plan and visible failure instead of losing progress on a failed update', () => {
    const steps = [step('old', 'task_plan', 10), { ...step('early-failure', 'task_plan', 15), state: 'failed' as const }, step('current', 'task_plan', 20), { ...step('failed', 'task_plan', 30), state: 'failed' as const }, step('another-task', 'task_plan', 40, 'other')]
    expect(assistantPresentation([], steps).map(item => item.id)).toEqual(['early-failure', 'current', 'failed', 'another-task'])
  })
  it('places completed artifacts after their answer without changing stored receipts', () => {
    const steps: AssistantStep[] = [step('read', 'file_read', 10), { ...step('write', 'file_write', 20), result: { text: '', payload: { kind: 'files', files: [] } } }, { ...step('plan', 'task_plan', 30), result: { text: '', payload: { kind: 'plan', steps: [{ text: '完成', state: 'completed' }] } } }]
    const before = structuredClone(steps), messages = [message('answer', 40)]
    const entries = assistantConversation(messages, steps, ['task'])
    expect(entries.map(item => item.kind)).toEqual(['activity', 'message'])
    expect(entries[0].kind === 'activity' && entries[0].steps.map(item => item.id)).toEqual(['read', 'plan'])
    expect(entries.at(-1)?.artifacts?.map(item => item.id)).toEqual(['write'])
    expect(steps).toEqual(before)
    expect(assistantConversation(messages, steps, []).map(item => item.id)).toEqual(['read', 'write', 'plan', 'answer'])
  })
  it('never moves artifacts across errors, user instructions, another task or pending questions', () => {
    const write: AssistantStep = { ...step('write', 'file_write', 10), result: { text: '', payload: { kind: 'files', files: [] } } }
    for (const barrier of [{ ...step('error', 'file_read', 20), state: 'failed' as const }, step('question', 'ask_user', 20), step('other', 'file_read', 20, 'other')]) {
      expect(assistantConversation([message('answer', 30)], [write, barrier], ['task']).map(item => item.id)).toEqual(['write', barrier.id, 'answer'])
    }
    const user: AssistantMessage = { ...message('instruction', 20), role: 'user' }
    expect(assistantConversation([user, message('answer', 30)], [write], ['task']).map(item => item.id)).toEqual(['write', 'instruction', 'answer'])
  })
})
