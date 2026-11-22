import { describe, it, expect } from 'vitest'
import { mkdtempSync, rmSync, readFileSync, existsSync, symlinkSync, mkdirSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { AgentService } from '../packages/agent/service.ts'
import { AssistantFiles } from '../packages/agent/files.ts'
import { AgentStore } from '../packages/agent/store.ts'
import { assistantTools, type AIChatRequest, type AIChatResult, type AssistantFile, type AssistantSession, type AssistantView, type AssistantTask } from '../packages/contracts/assistant.ts'
import type { LocalAIService } from '../packages/ai/service.ts'
import { defaultSettings, type Snapshot } from '../packages/contracts/index.ts'

const until = async (condition: () => boolean) => { const start = Date.now(); while (!condition()) { if (Date.now() - start > 20000) throw new Error('test timeout'); await new Promise(resolve => setTimeout(resolve, 20)) } }
const answer = (text: string, name?: string, args: Record<string, unknown> = {}): AIChatResult => ({ text, calls: name ? [{ id: randomUUID(), name, arguments: args }] : [], inputTokens: 100, outputTokens: 20 })
const snapshot = { settings: defaultSettings, displays: [], assets: [], generationJobs: [], wallpaperStatus: '' } as unknown as Snapshot
function service(root: string, chat: (request: AIChatRequest, signal: AbortSignal) => Promise<AIChatResult>) { return new AgentService(root, { node: resolve('.runtime/node/node.exe'), host: resolve('out/main/agent-host.js') }, { chat: (request: AIChatRequest, signal: AbortSignal, _delta: unknown, progress: (stage: string, waiting: boolean) => void) => { progress('正在处理', false); return chat(request, signal) } } as unknown as LocalAIService, { snapshot: () => snapshot, request: async () => { throw new Error('No desktop mutation in this test') } }, () => {}, () => {}) }
const submit = (sessionId: string, text: string) => ({ type: 'assistant.submit' as const, sessionId, requestId: randomUUID(), text, tools: [...assistantTools], desktopReference: false })

export function textPDF() {
  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> >> /Contents 4 0 R >>', '', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> >> /Contents 6 0 R >>', '', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
  for (const [i, text] of [[3, 'Budget 1200'], [5, 'Actual 900']] as const) { const stream = `BT /F1 12 Tf 72 720 Td (${text}) Tj ET`; objects[i] = `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream` }
  let text = '%PDF-1.4\n'; const offsets = [0]
  objects.forEach((object, i) => { offsets.push(text.length); text += `${i + 1} 0 obj\n${object}\nendobj\n` })
  const start = text.length; text += `xref\n0 8\n0000000000 65535 f \n${offsets.slice(1).map(offset => `${String(offset).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n${start}\n%%EOF`
  return Buffer.from(text)
}
describe('assistant task foundation', () => {
  it('runs a new send after Stop cleanup without resuming the old queue or overlapping model calls',async()=>{
    const root=mkdtempSync(join(tmpdir(),'too-stop-send-'));let release!:()=>void,calls=0,live=0,maximum=0
    const agent=service(root,async(_request,signal)=>{calls++;maximum=Math.max(maximum,++live);try{if(calls===1)await new Promise<void>((_resolve,reject)=>{release=()=>reject(signal.reason);signal.addEventListener('abort',()=>{}, {once:true})});return answer('新消息已处理')}finally{live--}})
    try{
      const session=await agent.command({type:'assistant.create'}) as AssistantSession
      const first=submit(session.id,'开始');await agent.command(first);await until(()=>calls===1)
      const old={...submit(session.id,'停止前排队'),mode:'queue' as const};await agent.command(old)
      const taskId=agent.store.taskForRequest(first.requestId)!.id
      const stop=agent.command({type:'assistant.cancel',taskId});await until(()=>agent.store.task(taskId)?.phase==='cancelling')
      const next={...submit(session.id,'停止后新发'),mode:'queue' as const};await agent.command(next)
      const duplicateStop=agent.command({type:'assistant.cancel',taskId})
      expect(agent.store.queue().find(q=>q.id===old.requestId)?.paused).toBe(true)
      expect(agent.store.queue().find(q=>q.id===next.requestId)?.paused).toBe(false);expect(calls).toBe(1)
      release();await Promise.all([stop,duplicateStop]);await until(()=>agent.store.taskForRequest(next.requestId)?.phase==='completed')
      expect(agent.store.task(taskId)?.phase).toBe('cancelled');expect(maximum).toBe(1);expect(calls).toBe(2)
      expect(agent.store.queue()).toHaveLength(1);expect(agent.store.queue()[0].paused).toBe(true)
    }finally{release?.();await agent.close();rmSync(root,{recursive:true,force:true})}
  },60000)
  it('extracts PDF pages in a worker, preserves immutable revisions and rejects cross-workspace paths and junctions', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-files-')), outside = mkdtempSync(join(tmpdir(), 'too-outside-')), store = new AgentStore(root)
    try {
      const session = store.create(), other = store.create(), files = new AssistantFiles(join(root, 'workspaces'), store, undefined, resolve('out/main/document-worker.js'))
      const input = await files.import(session.id, 'budget.pdf', textPDF().toString('base64'))
      expect(input.pages).toBe(2); expect((await files.read(session.id, input.id, 2)).text).toContain('Actual 900')
      const first = await files.write(session.id, '报告.md', '# 总结\n预算 1200'), second = await files.write(session.id, '报告.md', '# 总结\n实际 900', first.id)
      expect(second.revision).toBe(2); expect((await files.read(session.id, first.id)).text).toContain('1200')
      await expect(files.read(other.id, input.id)).rejects.toThrow('当前工作空间')
      await expect(files.write(session.id, '../outside.txt', 'no')).rejects.toThrow('文件名')
      await expect(files.write(session.id, 'run.cmd', 'no')).rejects.toThrow('支持')
      await expect(files.write(session.id, 'budget.pdf', 'no', input.id)).rejects.toThrow()
      await expect(files.import(session.id, 'broken.pdf', Buffer.from('broken').toString('base64'))).rejects.toThrow('PDF')
      await files.clone(session.id, other.id); expect((await files.read(other.id, first.id)).text).toContain('1200')
      const third = store.create(); mkdirSync(join(root, 'workspaces', third.id), { recursive: true }); symlinkSync(outside, join(root, 'workspaces', third.id, 'outputs'), 'junction')
      await expect(files.write(third.id, 'escape.txt', 'no')).rejects.toThrow('超出范围')
      expect(existsSync(join(outside, 'escape.txt'))).toBe(false)
    } finally { store.close(); rmSync(root, { recursive: true, force: true }); rmSync(outside, { recursive: true, force: true }) }
  }, 30000)
  it('runs file tools and a durable question through real Pi IPC, then returns a real versioned report', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-task-')); let index = 0, inputId = '', calls: AIChatRequest[] = []
    const agent = service(root, async request => {
      calls.push(request)
      switch (index++) {
        case 0: return answer('', 'files_list')
        case 1: return answer('', 'file_read', { fileId: inputId })
        case 2: return answer('', 'task_plan', { steps: [{ text: '阅读资料', state: 'completed' }, { text: '整理报告', state: 'running' }] })
        case 3: return answer('', 'ask_user', { question: '报告使用什么格式？', options: ['简短总结', '详细报告'] })
        case 4: return answer('', 'file_write', { name: 'report.md', text: '# 报告\n实际 900，预算 1200，节约 300。来源：budget.txt。' })
        default: return answer('报告已保存。')
      }
    })
    try {
      const session = await agent.command({ type: 'assistant.create' }) as AssistantSession
      const input = await agent.command({ type: 'assistant.import', sessionId: session.id, name: 'budget.txt', base64: Buffer.from('预算 1200，实际 900').toString('base64') }) as AssistantFile; inputId = input.id
      const command = { ...submit(session.id, '整理报告'), attachments: [input.id] }; await agent.command(command)
      await until(() => agent.overview().tasks[0].phase === 'waiting-user')
      expect(index).toBe(4)
      const question = agent.store.questions(session.id)[0]
      await agent.command({ type: 'assistant.answer', sessionId: session.id, questionId: question.id, text: '简短总结', requestId: randomUUID() })
      await until(() => ['completed', 'failed'].includes(agent.overview().tasks[0].phase))
      expect(agent.overview().tasks[0].error).toBeUndefined(); expect(JSON.stringify(calls[4])).toContain('简短总结')
      const output = agent.store.files(session.id).find(file => file.kind === 'output')!; expect((await agent.files.read(session.id, output.id)).text).toContain('节约 300')
      const view = await agent.command({ type: 'assistant.open', sessionId: session.id }) as AssistantView
      expect(view.messages[0].attachments).toEqual([input.id]); expect(view.steps.some(step => step.result?.payload?.kind === 'files')).toBe(true)
      const fork = await agent.command({ type: 'assistant.fork', sessionId: session.id, messageId: view.messages[0].id }) as AssistantSession
      const branched = await agent.command({ type: 'assistant.open', sessionId: fork.id }) as AssistantView
      expect(branched.messages.some(message => message.text === '报告已保存。')).toBe(false)
      expect((await agent.files.read(fork.id, output.id)).text).toContain('节约 300')
      const search = await agent.command({ type: 'assistant.search', query: '整理报告' }) as { sessionId: string }[]; expect(search.some(item => item.sessionId === session.id)).toBe(true)
      await agent.command(command); expect(index).toBe(6)
    } finally { await agent.close(); rmSync(root, { recursive: true, force: true }) }
  }, 60000)
  it('steers before stale side effects, processes queued input in order, and retains an editable paused queue after restart', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-queue-')); let release!: () => void, started = false, index = 0
    const requests: AIChatRequest[] = []
    let agent = service(root, async request => {
      requests.push(request)
      if (index++ === 0) { started = true; await new Promise<void>(resolve => { release = resolve }); return answer('', 'file_write', { name: 'wrong.txt', text: 'stale action' }) }
      if (index === 2) return answer('', 'file_write', { name: 'right.txt', text: 'correct action' })
      return answer('完成。')
    })
    try {
      const session = await agent.command({ type: 'assistant.create' }) as AssistantSession
      await agent.command(submit(session.id, '写 wrong.txt')); await until(() => started)
      const correction = { ...submit(session.id, '改为 right.txt，不要创建 wrong.txt'), mode: 'steer' as const }
      await agent.command(correction); await agent.command(correction)
      await expect(agent.command({ ...correction, text: 'different correction' })).rejects.toThrow('不同纠正')
      const queued = { ...submit(session.id, '下一条任务'), mode: 'queue' as const }; await agent.command(queued)
      release(); await until(() => agent.overview().tasks.length === 2 && agent.overview().tasks.every(task => task.phase === 'completed'))
      expect(JSON.stringify(requests[1])).toContain('不要创建 wrong.txt')
      expect(requests[1].messages.filter(message => message.role === 'user' && message.content.includes('不要创建 wrong.txt'))).toHaveLength(1)
      expect(agent.store.files(session.id).map(file => file.name)).toEqual(['right.txt'])
      expect(requests.at(-1)?.messages.some(message => message.role === 'user' && message.content === '下一条任务')).toBe(true)
      const paused = { ...submit(session.id, '重启后再处理'), mode: 'queue' as const }; agent.store.enqueue(paused, true)
      await agent.close(); let restartedCalls = 0
      agent = service(root, async () => { restartedCalls++; return answer('收到') })
      expect(agent.overview().queue![0].paused).toBe(true); expect(restartedCalls).toBe(0)
      await agent.command({ type: 'assistant.queue', id: paused.requestId, action: 'edit', text: '修改后的任务' })
      await agent.command({ type: 'assistant.queue', id: paused.requestId, action: 'resume' })
      await until(() => agent.store.taskForRequest(paused.requestId)?.phase === 'completed')
      expect(restartedCalls).toBe(1)
    } finally { release?.(); await agent.close(); rmSync(root, { recursive: true, force: true }) }
  }, 60000)
  it('preserves a question on application shutdown, resumes explicitly after restart and rejects answers to cancelled tasks', async () => {
    const root = mkdtempSync(join(tmpdir(), 'too-question-')); let index = 0
    let agent = service(root, async () => index++ === 0 ? answer('', 'ask_user', { question: '选择范围', options: ['资料一', '资料二'] }) : answer('继续完成'))
    try {
      const session = await agent.command({ type: 'assistant.create' }) as AssistantSession
      await agent.command(submit(session.id, '开始')); await until(() => agent.overview().tasks[0].phase === 'waiting-user')
      const question = agent.store.questions(session.id)[0]
      await agent.close()
      let requests: AIChatRequest[] = []
      agent = service(root, async request => { requests.push(request); return answer('已根据回答继续') })
      expect(agent.store.questions(session.id)[0].state).toBe('pending')
      await agent.command({ type: 'assistant.answer', sessionId: session.id, questionId: question.id, text: '资料二', requestId: randomUUID() })
      await until(() => agent.overview().tasks[0].phase === 'completed')
      expect(JSON.stringify(requests[0])).toContain('我的回答：资料二')
      agent.store.saveQuestion({ ...question, id: randomUUID(), state: 'pending' })
      await agent.command({ type: 'assistant.cancel', taskId: question.taskId })
      const cancelled = agent.store.questions(session.id).at(-1)!
      expect(agent.store.task(question.taskId)?.phase).toBe('cancelled')
      await expect(agent.command({ type: 'assistant.answer', sessionId: session.id, questionId: cancelled.id, text: '资料一', requestId: randomUUID() })).rejects.toThrow('取消')
    } finally { await agent.close(); rmSync(root, { recursive: true, force: true }) }
  }, 60000)
})
