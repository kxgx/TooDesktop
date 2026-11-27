import { mkdir, writeFile, lstat, realpath, rm } from 'node:fs/promises'
import type { BrowserPage } from '../contracts/browser.ts'
import { piTools, type PiInfo } from '../contracts/pi.ts'
import { randomUUID, createHash } from 'node:crypto'
import { join, dirname, resolve, relative, sep } from 'node:path'
import { z } from 'zod'
import { aiChatRequestSchema, assistantToolSchema, type AssistantMessage, type AssistantOverview, type AssistantTask, type AssistantUpdate, type AssistantView, type HostMessage, type AssistantResult, type AssistantStep } from '../contracts/assistant.ts'
import type { Command, Snapshot, Reply } from '../contracts/index.ts'
import type { LocalAIService } from '../ai/service.ts'
import { ModelRouter, modelChoice } from '../ai/model-router.ts'
import { managedModel } from '../contracts/models.ts'
import { AgentClient, type HostPaths } from './client.ts'
import { AgentStore, settled } from './store.ts'
import { toolDefinitions } from './tools.ts'
import runtimeConfig from '../../config/agent-runtime.json' with { type: 'json' }
import { assetReference, desktopPayload, toolResult } from './tool-results.ts'
import { AssistantFiles, type FilePort } from './files.ts'
import type { AssistantQuestion } from '../contracts/assistant.ts'
import { WorkspaceService } from './workspaces.ts'
import { terminalText } from '../contracts/terminal-text.ts'

type CorePort = { snapshot(): Snapshot; request(command: Command): Promise<Reply> }
const browserText = (page: BrowserPage) => JSON.stringify(page) + (page.closed ? '' : '\n操作此页面时，browser_action的snapshot必须原样使用字符串：' + page.snapshot + '；ref从controls选择整数，不能使用网页正文代替snapshot。')
const messageSchema = z.array(z.object({ id: z.string(), role: z.enum(['user', 'assistant']), text: z.string().max(200000), timestamp: z.number(), taskId: z.string().uuid().optional(), attachments: z.array(z.string().uuid()).optional() })).max(4000)
const toolSchema = z.object({ toolCallId: z.string().min(1).max(200), name: assistantToolSchema, args: z.unknown() }).strict()
type Submit = Extract<Command, { type: 'assistant.submit' }>
export class AgentService {
  readonly store: AgentStore
  readonly client: AgentClient
  readonly files: AssistantFiles
  readonly workspaces: WorkspaceService
  private sequence = 0
  private closed = false
  private closing = false
  private questionWaiters = new Map<string, (answer?: string) => void>()
  private correcting = false
  private startingQueue = false
  private pendingSubmissions = 0
  private changingWorkspace = false
  private imports = new Set<Promise<unknown>>()
  private views = new Map<string, AssistantMessage[]>()
  private active?: { task: AssistantTask; controller: AbortController; tools: Submit['tools']; work?: Promise<void>; io: Set<Promise<void>>; models: Map<string, AbortController> }
  private timer?: NodeJS.Timeout
  constructor(private root: string, paths: HostPaths, private ai: LocalAIService, private core: CorePort, private changed: (update: AssistantUpdate) => void, private record: (level: 'info' | 'error', message: string, details?: Record<string, unknown>) => void, private port?: FilePort, private router?: ModelRouter,private persona?:string,/** What compaction keeps (companion chats keep relationship and feelings, not tasks). */private compaction?:string) {
    this.store = new AgentStore(root); this.client = new AgentClient(root, paths, details => this.record('error', '助手运行组件故障', details))
    this.files = new AssistantFiles(join(root, 'workspaces'), this.store, port, join(dirname(paths.host), 'document-worker.js'))
    this.workspaces = new WorkspaceService(join(root, 'projects'), this.store, port)
    this.client.onMessage = message => {
      const run = this.active
      if (!run || message.taskId !== run.task.id || message.sessionId !== run.task.sessionId) return
      const work = this.handle(message).catch(() => { this.record('error', '助手进程消息处理失败', { stage: run.task.phase, type: message.type }); run.controller.abort() }).finally(() => run.io.delete(work))
      run.io.add(work)
    }
    this.client.onExit = () => { for (const model of this.active?.models.values() || []) model.abort(); for (const waiter of this.questionWaiters.values()) waiter(); this.record('info', '助手进程已退出') }
  }
  overview(): AssistantOverview { return { workspaces: this.store.workspaces(), models: this.router?.list() || [managedModel], sessions: this.store.sessions(), tasks: this.store.tasks(), queue: this.store.queue().map(({ id, sessionId, command, paused }) => ({ id, sessionId, text: command.text, paused })), ready: this.client.available(), detail: this.client.available() ? '本地助手组件已就绪' : '助手运行组件缺失，请使用完整版本' } }
  diagnostics() { return { ready: this.client.available(), node: runtimeConfig.nodeVersion, pi: runtimeConfig.piVersion, sessions: this.store.sessions().length, tasks: this.store.tasks().slice(0, 20).map(({ id, phase, stage }) => ({ id, phase, stage })) } }
  // Internal companion capability, deliberately absent from generic renderer commands.
  async clearHistory(sessionId:string){
    z.string().uuid().parse(sessionId);this.store.session(sessionId)
    if(this.active?.task.sessionId===sessionId)await this.cancel(this.active.task.id)
    if(this.active)throw Error('当前还有任务，请先停止再清空')
    await this.client.close()
    const parent=resolve(this.root,'sessions'),path=resolve(parent,sessionId)
    if(relative(parent,path)!==sessionId)throw Error('当前会话路径无效')
    const info=await lstat(path).catch(error=>{if(error.code==='ENOENT')return undefined;throw error})
    if(info){
      if(info.isSymbolicLink()||!info.isDirectory())throw Error('当前会话路径不是独立目录')
      const canonicalParent=await realpath(parent),canonicalPath=await realpath(path)
      if(relative(canonicalParent,canonicalPath)!==sessionId)throw Error('当前会话路径超出范围')
      await rm(canonicalPath,{recursive:true,force:true})
    }
    this.store.clearSession(sessionId);this.views.delete(sessionId);this.emit()
  }
  private view(sessionId: string): AssistantView { return { sessionId, messages: this.views.get(sessionId) || [], steps: this.store.steps(sessionId), files: this.store.files(sessionId), questions: this.store.questions(sessionId) } }
  private emit(sessionId?: string, throttle = false) {
    if (this.closed) return
    if (throttle) { if (!this.timer) this.timer = setTimeout(() => { this.timer = undefined; this.emit(sessionId) }, 80); return }
    if (this.timer) { clearTimeout(this.timer); this.timer = undefined }
    this.changed({ sequence: ++this.sequence, overview: this.overview(), ...(sessionId ? { view: this.view(sessionId) } : {}) })
  }
  private phase(phase: AssistantTask['phase'], stage: string) {
    const run = this.active; if (!run || run.task.phase === 'cancelling') return
    run.task = { ...run.task, phase, stage, updatedAt: new Date().toISOString() }; this.store.saveTask(run.task); this.emit(run.task.sessionId)
  }
  async command(command: Extract<Command, { type: `assistant.${string}` }>) {
    if (this.closed || this.closing) throw new Error('助手正在退出')
    if(command.type.startsWith('assistant.pi.')) return this.piControl(command as Extract<Command,{type:`assistant.pi.${string}`}>)
    switch (command.type) {
      case 'assistant.models': return this.router?.list() || [managedModel]
      case 'assistant.model.save':
      case 'assistant.model.remove': {
        if (!this.router) throw new Error('模型设置尚未就绪')
        if (this.active || this.store.queue().length || this.store.sessions().some(session => this.store.questions(session.id).some(question => question.state === 'pending'))) throw new Error('请先完成或取消现有任务、提问与排队消息，再修改模型配置')
        const result = command.type === 'assistant.model.save' ? this.router.save(command.profile, command.apiKey) : this.router.remove(command.id)
        this.emit(); return result
      }
      case 'assistant.model.test': if (!this.router) throw new Error('模型设置尚未就绪'); return this.router.test(command.id)
      case 'assistant.list': return this.overview()
      case 'assistant.retry': {
        this.pendingSubmissions++
        try { return await this.retry(command) } finally { this.pendingSubmissions-- }
      }
      case 'assistant.archived': return this.store.sessions(true)
      case 'assistant.restore': this.store.restore(command.sessionId); this.emit(); return
      case 'assistant.workspace.create': { const item = await this.workspaces.create(command.name, command.storage); this.emit(); return item }
      case 'assistant.workspace.update': {
        this.workspaceIdle(); const item = this.store.workspace(command.id)
        this.store.saveWorkspace({ ...item, name: command.name, instructions: command.instructions, writable: command.writable, revision: item.revision + 1 }); this.emit(); return
      }
      case 'assistant.workspace.archive': {
        this.workspaceIdle(); const item = this.store.workspaces().find(item => item.id === command.id); if (!item) throw new Error('工作区不存在')
        this.store.saveWorkspace({ ...item, archived: command.archived, revision: item.revision + 1 }); this.emit(); return
      }
      case 'assistant.workspace.relink': {
        this.workspaceIdle(); this.changingWorkspace = true
        try { await this.workspaces.relink(command.id); this.emit(); return } finally { this.changingWorkspace = false }
      }
      case 'assistant.workspace.assign': this.workspaceIdle(); this.store.assign(command.sessionId, command.workspaceId); this.emit(command.sessionId); return
      case 'assistant.workspace.folder': return this.workspaces.folder(command.id)
      case 'assistant.workspace.list': return this.workspaces.list(await this.workspaces.binding(command.id), command.path, command.query, command.content)
      case 'assistant.workspace.read': return this.workspaces.read(await this.workspaces.binding(command.id), command.path, command.offset, 30000)
      case 'assistant.create': { const session = this.store.create(command.workspaceId); this.emit(); return session }
      case 'assistant.open': {
        this.store.session(command.sessionId)
        if (this.active?.task.sessionId !== command.sessionId) this.views.set(command.sessionId, messageSchema.parse(await this.client.request('history', command.sessionId)))
        return this.view(command.sessionId)
      }
      case 'assistant.rename': this.store.rename(command.sessionId, command.title); this.emit(); return
      case 'assistant.archive':
        if (this.active?.task.sessionId === command.sessionId) throw new Error('请先停止正在执行的任务')
        if (this.store.queue().some(item => item.sessionId === command.sessionId) || this.store.questions(command.sessionId).some(item => item.state === 'pending')) throw new Error('请先处理或取消此会话中的排队任务与提问')
        this.store.archive(command.sessionId); this.views.delete(command.sessionId); this.emit(); return
      case 'assistant.submit': {
        this.pendingSubmissions++
        try { return await this.submit(command) } finally { this.pendingSubmissions-- }
      }
      case 'assistant.act': return this.act(command)
      case 'assistant.cancel': return this.cancel(command.taskId)
      case 'assistant.import': {
        if (this.imports.size >= 2) throw new Error('正在解析其他附件，请稍后再添加')
        const work = this.files.import(command.sessionId, command.name, command.base64); this.imports.add(work)
        try { const file = await work; this.emit(command.sessionId); return file } finally { this.imports.delete(work) }
      }
      case 'assistant.browser.hide': this.store.session(command.sessionId); this.port?.browser?.hide(command.sessionId); return
      case 'assistant.browser.status': return this.port?.browser?.status() || []
      case 'assistant.browser.layout': if (command.sessionId) this.store.session(command.sessionId); this.port?.browser?.layout(command.sessionId,command.bounds); return
      case 'assistant.browser.navigate': this.store.session(command.sessionId); if (!this.port?.browser) throw new Error('网页组件不可用'); return this.port.browser.open(command.sessionId,{url:command.url})
      case 'assistant.browser.action': this.store.session(command.sessionId); if (!this.port?.browser) throw new Error('网页组件不可用'); return this.port.browser.action(command.sessionId,command.action)
      case 'assistant.browser.show': this.store.session(command.sessionId); if (!this.port?.browser) throw new Error('网页组件不可用'); return this.port.browser.show(command.sessionId);
      case 'assistant.files': this.store.session(command.sessionId); return this.store.files(command.sessionId)
      case 'assistant.file': if (command.action === 'run') { if (!this.port?.browser) throw new Error('网页组件不可用'); return this.port.browser.open(command.sessionId, await this.files.browserTarget(command.sessionId, command.fileId)) }; return command.action === 'preview' ? this.files.read(command.sessionId, command.fileId, command.page || 1, command.offset || 0, 100000) : this.files.reveal(command.sessionId, command.fileId)
      case 'assistant.folder': return this.files.folder(command.sessionId)
      case 'assistant.answer': return this.answer(command)
      case 'assistant.queue': {
        const item = this.store.queue().find(item => item.id === command.id); if (!item) return
        if (command.action === 'remove') this.store.removeQueued(item.id)
        if (command.action === 'edit') { if (!command.text) throw new Error('排队消息不能为空'); this.store.updateQueued(item.id, { ...item.command, text: command.text }, item.paused) }
        if (command.action === 'up') this.store.moveQueuedUp(item.id)
        if (command.action === 'resume') this.store.updateQueued(item.id, item.command, false)
        this.emit(item.sessionId); this.drainQueue(); return
      }
      case 'assistant.search': {
        const result: { sessionId: string; title: string; excerpt: string }[] = [], query = command.query.toLocaleLowerCase()
        for (const session of this.store.sessions()) {
          const messages = this.active?.task.sessionId === session.id ? this.views.get(session.id) || [] : messageSchema.parse(await this.client.request('history', session.id))
          const match = messages.find(message => message.text.toLocaleLowerCase().includes(query))
          if (match || session.title.toLocaleLowerCase().includes(query)) { const index = match?.text.toLocaleLowerCase().indexOf(query) || 0; result.push({ sessionId: session.id, title: session.title, excerpt: match?.text.slice(Math.max(0, index - 30), index + 100) || '' }) }
        }
        return result
      }
      case 'assistant.fork': {
        if (this.active) throw new Error('请等待任务结束再创建分支')
        const source = this.store.session(command.sessionId), target = this.store.create(source.workspaceId || undefined)
        try {
          await this.files.clone(source.id, target.id)
          const facts = this.store.steps(source.id).map(step => `${step.label}: ${step.state} ${step.result?.text || '未知结果'}`.slice(0, 800)).slice(-60).join('\n')
          const messages = messageSchema.parse(await this.client.request('fork', source.id, { targetId: target.id, messageId: command.messageId, facts }))
          this.store.rename(target.id, `${source.title.slice(0, 65)} · 分支`); this.views.set(target.id, messages); this.emit(target.id); return this.store.session(target.id)
        } catch (error) { this.store.archive(target.id); throw error }
      }
    }
  }
  private async piControl(command: Extract<Command,{type:`assistant.pi.${string}`}>) {
    if(command.type==='assistant.pi.resources')return this.client.request('control',randomUUID(),{action:'resources'})
    if(command.type==='assistant.pi.directory') {
      const session=this.store.session(command.sessionId)
      const root=await realpath(await this.sessionDirectory(session.id))
      // 真实路径规整后仍须校验根目录严格位于工作区基目录之内：防止 junction/符号链接把会话目录重定向到外部。
      const base=await realpath(join(this.root,'workspaces'))
      if(!root.startsWith(base+sep))throw new Error('工作区目录不可用，请在助手设置中重新关联文件夹')
      const binding=session.workspaceId?await this.workspaces.binding(session.workspaceId):{id:session.id,name:'会话目录',root,storage:'managed' as const,directory:root,instructions:'',writable:true,archived:false,revision:1}
      if(command.action==='read')return this.workspaces.read(binding,command.path,command.offset||0)
      if(command.action==='folder'){if(!this.port)throw new Error('文件夹打开组件不可用');return this.port.folder(binding.root)}
      return this.workspaces.list(binding,command.path,command.query,command.content||false)
    }
    if(command.type==='assistant.pi.info') {this.store.session(command.sessionId);return this.client.request('control',command.sessionId,{action:'info'})}
    this.workspaceIdle()
    this.changingWorkspace = true
    try { return await this.piControlIdle(command) } finally { this.changingWorkspace = false }
  }
  private async piControlIdle(command: Extract<Command,{type:`assistant.pi.${string}`}>) {
    const id='sessionId' in command?command.sessionId:randomUUID()
    if('sessionId' in command)this.store.session(id)
    if(command.type==='assistant.pi.resources')return this.client.request('control',id,{action:'resources'})
    if(command.type==='assistant.pi.resource.save'||command.type==='assistant.pi.resource.remove'||command.type==='assistant.pi.package') {
      const {type,...value}=command; return this.client.request('control',id,{action:type.slice('assistant.pi.'.length),value})
    }
    if(command.type==='assistant.pi.tree') { this.views.set(id,messageSchema.parse(await this.client.request('control',id,{action:'tree',value:command.entryId})));this.emit(id);return this.view(id) }
    if(command.type==='assistant.pi.clone'||command.type==='assistant.pi.import') {
      const source=command.type==='assistant.pi.clone'?this.store.session(id):undefined,target=this.store.create(source?.workspaceId||undefined)
      try { if(source)await this.files.clone(source.id,target.id)
        const history=await this.client.request('control',source?.id||target.id,{action:source?'clone':'import',value:command.type==='assistant.pi.import'?command.text:target.id})
        this.views.set(target.id,messageSchema.parse(history));this.store.rename(target.id,source?source.title.slice(0,65)+' · 副本':command.type==='assistant.pi.import'?command.name.replace(/\.jsonl$/i,'').slice(0,80)||'导入会话':'新会话');this.emit(target.id);return this.store.session(target.id)
      } catch(error){this.store.archive(target.id);throw error}
    }
    if(command.type==='assistant.pi.export') {
      const text=await this.client.request('control',id,{action:'export',value:command.format}) as string,directory=join(this.root,'exports');await mkdir(directory,{recursive:true});const path=join(directory,id+'-'+Date.now()+'.'+command.format);await writeFile(path,text,{flag:'wx'});await this.port?.reveal(path);return {name:path.split(/[\\/]/).at(-1)}
    }
  }
  private workspaceIdle() { if (this.changingWorkspace || this.pendingSubmissions || this.startingQueue || this.active || this.store.queue().length || this.store.hasPendingQuestions()) throw new Error('请先完成或取消任务、提问和排队消息，再更改工作区绑定或权限') }
  private act(command: Extract<Command, { type: 'assistant.act' }>) {
    const session = this.store.session(command.sessionId), requestKey = JSON.stringify({ source: command.sourceStepId, action: command.action }), existing = this.store.taskForRequest(command.requestId)
    if (existing) { if (existing.sessionId !== session.id || existing.requestKey !== requestKey) throw new Error('重复请求编号对应不同操作'); return existing }
    if (this.active) throw new Error('请等待当前操作完成，或先停止助手')
    const source = this.store.step(command.sourceStepId)?.step
    if (!source || source.sessionId !== session.id) throw new Error('操作来源不存在，请重新打开会话')
    const action = command.action, payload = source.result?.payload
    if (action.kind === 'wallpaper') {
      const allowed = source.state === 'completed' && (payload?.kind === 'assets' ? payload.assets.some(asset => asset.id === action.assetId) : payload?.kind === 'wallpaper' ? payload.asset.id === action.assetId : source.tool === 'wallpaper_apply' && source.result?.assetId === action.assetId)
      if (!allowed) throw new Error('该素材不在此卡片的结果中，请重新查找')
    } else if (!['desktop_status', 'wallpaper_apply'].includes(source.tool)) throw new Error('此卡片不支持读取桌面')
    const tool = action.kind === 'wallpaper' ? 'wallpaper_apply' : 'desktop_status'
    const args = action.kind === 'wallpaper' ? { assetId: action.assetId, displayId: action.displayId, scope: action.scope, fit: action.fit } : {}
    const now = new Date().toISOString(), task: AssistantTask = { id: randomUUID(), sessionId: session.id, phase: 'executing-tool', stage: toolDefinitions[tool].label, origin: 'user', requestKey, createdAt: now, updatedAt: now }
    const step: AssistantStep = { id: `${session.id}:${command.requestId}`, taskId: task.id, sessionId: session.id, tool, label: task.stage, state: 'running', origin: 'user', sourceStepId: source.id, startedAt: now, inputSummary: this.inputSummary(tool, args) }
    this.store.createTask(task, command.requestId); this.store.createStep(step, JSON.stringify(args))
    const run = this.active = { task, controller: new AbortController(), tools: [], io: new Set<Promise<void>>(), models: new Map<string, AbortController>(), work: undefined as Promise<void> | undefined }
    run.work = (async () => {
      try { const result = await this.executeTool(tool, args, run.controller.signal); this.store.saveStep({ ...step, state: 'completed', finishedAt: new Date().toISOString(), result }) }
      catch (error) {
        const message = error instanceof Error ? error.message : '操作未完成'
        this.store.saveStep({ ...step, state: 'failed', finishedAt: new Date().toISOString(), result: { text: message } }); run.task.error = message
        this.record('error', '卡片操作未完成', { taskId: task.id, stage: tool })
      } finally {
        run.task = { ...run.task, phase: run.task.error ? 'failed' : 'completed', stage: run.task.error ? '操作未完成' : '操作已完成', updatedAt: new Date().toISOString() }
        this.store.saveTask(run.task); if (this.active === run) this.active = undefined; this.emit(session.id); this.drainQueue()
      }
    })()
    this.emit(session.id); return task
  }
  private async retry(command: Extract<Command, { type: 'assistant.retry' }>) {
    const source = this.store.task(command.taskId), existing = this.store.taskForRequest(command.requestId)
    if (existing) {
      if (existing.sessionId !== command.sessionId || existing.retryOf !== command.taskId) throw new Error('重试请求编号已被其他操作使用')
      return existing
    }
    const session = this.store.session(command.sessionId)
    if (!source || source.sessionId !== session.id || source.origin === 'user') throw new Error('原任务不存在或不支持会话重试')
    const eligible = () => this.store.tasks().find(task => task.sessionId === session.id)?.id === source.id && settled(source.phase)
    if (this.active || !eligible()) throw new Error('只能重试当前会话最后一项已结束的任务')
    const workspace = session.workspaceId ? await this.workspaces.binding(session.workspaceId) : undefined
    if (JSON.stringify(workspace) !== JSON.stringify(source.workspace)) throw new Error('工作区范围已改变，请核对后发送新的要求')
    const history = messageSchema.parse(await this.client.request('history', session.id))
    if (!history.some(message => message.taskId === source.id && message.role === 'user')) throw new Error('原请求未保存或已切换会话分支，请重新发送要求')
    if (this.active || !eligible()) throw new Error('任务已更新，请勿重复重试')
    // Resume the existing transcript, never replay a shell command or completed tool batch.
    return this.submit({ type:'assistant.submit', sessionId:session.id, requestId:command.requestId, text:source.phase === 'completed' ? '请重新检查上一项请求并完整回答。保留已完成的操作；需要工具时先核对现状，不要重复写入或执行已有操作。' : '继续完成上一项未完成的请求。保留已完成的回复和操作，先核对工具回执；结果不确定的操作先检查实际状态，再处理剩余步骤，不要重复已成功的操作。', tools:source.tools || [...new Set(this.store.steps(session.id).filter(step=>step.taskId===source.id).map(step=>step.tool))], desktopReference:false, modelId:source.model?.id, modelRevision:source.model?.revision }, false, source.id)
  }
  private async submit(command: Submit, fromQueue = false, retryOf?: string) {
    if (this.changingWorkspace) throw new Error('正在重新关联工作区，请完成目录选择后再发送')
    const session = this.store.session(command.sessionId), existing = this.store.taskForRequest(command.requestId)
    const profile = this.router ? this.router.resolve(command.modelId, command.modelRevision) : managedModel
    if (!this.router && command.modelId && command.modelId !== managedModel.id) throw new Error('模型配置不存在')
    const workspace = session.workspaceId ? await this.workspaces.binding(session.workspaceId) : undefined
    command = { ...command, modelId: profile.id, modelRevision: profile.revision, tools: profile.tools ? command.tools.filter(name => (!workspace || workspace.writable || !['write','edit','bash','powershell','extension'].includes(name)) && (!name.startsWith('workspace_') || !!workspace && (workspace.writable || !['workspace_write', 'workspace_edit'].includes(name)))) : [] }
    const selectedImages = (command.attachments || []).filter(id => this.files.get(session.id, id).image)
    if (selectedImages.length > 6) throw new Error('每条消息最多发送6张图片')
    if (selectedImages.length && !profile.vision) throw new Error('所选模型未启用看图能力，请选择视觉模型')
    const requestKey = createHash('sha256').update(JSON.stringify({ text: command.text, tools: command.tools, attachments: command.attachments || [], desktopReference: command.desktopReference, modelId: command.modelId, modelRevision: command.modelRevision, ...(command.operation?{operation:command.operation}:{}) })).digest('hex')
    if (existing) { if (existing.sessionId !== session.id || existing.requestKey && existing.requestKey !== requestKey) throw new Error('重复请求编号对应不同消息'); return existing }
    for (const id of command.attachments || []) this.files.get(session.id, id)
    if (command.mode === 'steer') {
      const existingControl = this.store.control(command.requestId)
      if (existingControl) {
        if (existingControl.sessionId !== session.id || existingControl.requestKey !== requestKey) throw new Error('重复请求编号对应不同纠正')
        if (!existingControl.accepted) throw new Error('此前纠正的送达结果不确定，请查看会话后再决定是否重发')
        return existingControl
      }
      const run = this.active
      if (!run || run.task.sessionId !== session.id || ['preparing', 'compacting', 'cancelling', 'waiting-user'].includes(run.task.phase)) throw new Error('当前任务暂不能接收纠正，请回答提问或排队下一条')
      if (run.task.model && (run.task.model.id !== profile.id || run.task.model.revision !== profile.revision)) throw new Error('纠正沿用当前任务模型；切换模型请排队下一条')
      if (command.attachments?.length) throw new Error('执行中纠正暂只支持文字；新附件请排队发送')
      if (this.correcting) throw new Error('上一条纠正正在送达，请稍候')
      this.correcting = true
      const control = { sessionId: session.id, taskId: run.task.id, requestKey, accepted: false }; this.store.saveControl(command.requestId, control)
      try { await this.client.request('steer', session.id, command.text, run.task.id); this.store.saveControl(command.requestId, { ...control, accepted: true }); return run.task } catch (error) { this.correcting = false; throw error }
    }
    const queued = this.store.queue().find(item => item.id === command.requestId)
    if (queued && !fromQueue) { if (JSON.stringify(queued.command) !== JSON.stringify(command)) throw new Error('重复请求编号对应不同消息'); return queued }
    if (command.mode === 'queue') { if (this.store.queue().length >= 30) throw new Error('排队消息已达 30 条，请先处理现有任务'); this.store.enqueue(command); this.emit(session.id); this.drainQueue(); return { queued: true } }
    if (this.active) throw new Error('助手正在处理另一项任务，请完成或停止后再发送')
    if (this.store.questions(session.id).some(question => question.state === 'pending')) throw new Error('请先回答或取消此会话的提问')
    if (!this.client.available()) throw new Error('助手运行组件缺失，请使用完整版本')
    const now = new Date().toISOString(), task: AssistantTask = { id: randomUUID(), sessionId: session.id, phase: 'preparing', stage: '准备会话', createdAt: now, updatedAt: now, requestKey, model: modelChoice(profile), workspace, tools:command.tools, ...(retryOf ? {retryOf} : {}) }
    this.store.createTask(task, command.requestId)
    if (session.title === '新会话') this.store.rename(session.id, command.text.slice(0, 30))
    const run = this.active = { task, controller: new AbortController(), tools: [...new Set(command.tools)], io: new Set<Promise<void>>(), models: new Map<string, AbortController>(), work: undefined as Promise<void> | undefined }
    run.work = this.perform(command, run)
    this.emit(session.id); return task
  }
  private async perform(command: Submit, run: NonNullable<AgentService['active']>) {
    let failure: string | undefined
    try {
      const history = messageSchema.parse(await this.client.request('history', command.sessionId))
      run.controller.signal.throwIfAborted()
      this.views.set(command.sessionId, [...history, { id: command.requestId, role: 'user', text: command.text, timestamp: Date.now(), taskId: run.task.id, attachments: command.attachments }]); this.emit(command.sessionId)
      const reference = command.desktopReference ? JSON.stringify(this.desktopStatus()) : undefined
      const receipts = this.store.steps(command.sessionId).filter(step => step.origin === 'user' && step.state !== 'running').slice(-200).map(step => ({ id: step.id, text: `${step.finishedAt || step.startedAt} ${step.label}：${step.state}。${step.result?.text || '结果未知'}`.slice(0, 2400) }))
      const allFiles = this.store.files(command.sessionId), indexed = [...allFiles.filter(file => command.attachments?.includes(file.id)), ...allFiles.filter(file => !command.attachments?.includes(file.id)).slice(-28)]
      const files = indexed.map(({ id, name, kind, pages, revision, image }) => ({ id, name, kind, pages, revision, image: !!image, attached: command.attachments?.includes(id) || false }))
      const images = await Promise.all((command.attachments || []).filter(id => this.files.get(command.sessionId, id).image).map(id => this.files.image(command.sessionId, id)))
      await this.client.request('run', command.sessionId, { text: command.text, model: run.task.model, operation: command.operation, cwd: run.task.workspace?.root || await this.sessionDirectory(command.sessionId), workspace: run.task.workspace ? { name: run.task.workspace.name, instructions: run.task.workspace.instructions, writable: run.task.workspace.writable } : undefined, images, reference, files: JSON.stringify(files), attachments: command.attachments, tools: run.tools, receipts,persona:this.persona,compaction:this.compaction }, run.task.id)
    } catch (error) { failure = error instanceof Error ? error.message.replace(/^context_length_exceeded:\s*/, '').slice(0, 500) : '助手请求失败' }
    finally {
      await Promise.allSettled([...run.io])
      try { this.views.set(command.sessionId, messageSchema.parse(await this.client.request('history', command.sessionId))) } catch { /* Preserve visible partial text after a host failure. */ }
      const cancelled = run.controller.signal.aborted
      const questionPaused = this.closing && this.store.questions(command.sessionId).some(question => question.taskId === run.task.id && question.state === 'pending')
      run.task = { ...run.task, phase: questionPaused ? 'interrupted' : cancelled ? 'cancelled' : failure ? 'failed' : 'completed', stage: questionPaused ? '等待回答，重新打开后可继续；此前操作保留' : cancelled ? '已停止；此前完成的操作仍保留' : failure ? '本次处理失败' : '已完成', updatedAt: new Date().toISOString(), error: cancelled ? undefined : failure }
      this.store.saveTask(run.task)
      this.record(failure && !cancelled ? 'error' : 'info', '助手任务结束', { taskId: run.task.id, stage: run.task.phase, toolCount: this.store.steps(command.sessionId).filter(step => step.taskId === run.task.id).length })
      if (this.active === run) this.active = undefined
      this.correcting = false
      if (failure && !cancelled) for (const item of this.store.queue()) this.store.updateQueued(item.id, item.command, true)
      this.emit(command.sessionId)
      this.drainQueue()
    }
  }
  private desktopStatus() { const snapshot = this.core.snapshot(); return { displays: snapshot.displays, settings: snapshot.settings, status: snapshot.wallpaperStatus } }
  private async handle(message: HostMessage) {
    const run = this.active!; const sessionId = run.task.sessionId
    if(message.type==='extension-event') {
      const event=z.object({state:z.enum(['running','completed','failed']),toolCallId:z.string().max(200).optional(),name:z.string().max(100),text:z.string().max(30000)}).parse(message.data),id=sessionId+':'+(event.toolCallId||message.id),old=this.store.step(id)?.step
      const step:AssistantStep={id,taskId:run.task.id,sessionId,tool:'extension',label:event.name,state:event.state,startedAt:old?.startedAt||new Date().toISOString(),...(event.state!=='running'?{finishedAt:new Date().toISOString(),result:{text:event.text,payload:{kind:'terminal',command:event.name,output:event.text}}}:{inputSummary:event.text})}
      if(old)this.store.saveStep(step);else this.store.createStep(step,'{}');this.emit(sessionId);return
    }
    if(message.type==='extension-ui') {
      const data=z.object({title:z.string().max(1000),options:z.array(z.string().max(200)).max(6).default([])}).parse(message.data),id=sessionId+':'+message.id
      const step:AssistantStep={id,taskId:run.task.id,sessionId,tool:'ask_user',state:'running',label:'扩展需要输入',startedAt:new Date().toISOString()};this.store.createStep(step,'{}')
      try{const result=await this.ask(step,{question:data.title,options:data.options},run.controller.signal);this.store.saveStep({...step,state:'completed',result});this.client.send({id:message.id,type:'reply',data:result.payload?.kind==='question'?result.payload.answer:''})}catch(error){this.client.send({id:message.id,type:'reply',error:'扩展输入已取消'})}return
    }
    if (message.type === 'tool-error') {
      const call = z.object({ name: assistantToolSchema, toolCallId: z.string().min(1).max(200) }).parse(message.data), id = `${sessionId}:${call.toolCallId}`
      if (!this.store.step(id)) {
        this.store.createStep({ id, taskId: run.task.id, sessionId, tool: call.name, state: 'failed', label: toolDefinitions[call.name].label, startedAt: new Date().toISOString(), finishedAt: new Date().toISOString(), result: { text: '工具参数未通过校验，尚未执行。助手需要调整参数后继续；可复制诊断。' } }, '{}')
        this.record('error', '助手工具参数未通过校验', { taskId: run.task.id, stage: call.name }); this.emit(sessionId)
      }
      return
    }
    if (message.type === 'user') { const text = z.string().max(12000).parse(message.data); this.views.set(sessionId, [...this.views.get(sessionId) || [], { id: message.id, role: 'user', text, timestamp: Date.now(), taskId: run.task.id }]); this.emit(sessionId); return }
    if (message.type === 'text') {
      const delta = z.string().max(100000).parse(message.data), messages = this.views.get(sessionId) || []
      let current = messages.find(item => item.id === message.id)
      if (!current) { current = { id: message.id, role: 'assistant', text: '', timestamp: Date.now(), taskId: run.task.id }; messages.push(current) }
      current.text += delta; this.views.set(sessionId, messages); this.emit(sessionId, true); return
    }
    if (message.type === 'phase') {
      if (message.data === 'continuing') this.phase('streaming', '回复较长，正在继续生成')
      else this.phase('compacting', run.task.model?.location === 'remote' ? '正在通过所选远程模型整理上下文' : '正在整理会话上下文')
      return
    }
    if (message.type === 'model-cancel') { run.models.get(message.id)?.abort(); return }
    try {
      run.controller.signal.throwIfAborted()
      if (message.type === 'model') {
        this.correcting = false
        if (run.models.size) throw new Error('助手不允许并发模型请求')
        const request = aiChatRequestSchema.parse(message.data), controller = new AbortController(); run.models.set(message.id, controller)
        try {
          const signal = AbortSignal.any([run.controller.signal, controller.signal])
          const delta = (text: string) => this.client.send({ id: message.id, type: 'delta', data: text })
          const progress = (stage: string, waiting: boolean) => this.phase(waiting ? 'waiting-resource' : 'streaming', stage)
          const result = this.router ? await this.router.chat(request, run.task.model || managedModel, signal, delta, progress) : await this.ai.chat(request, signal, delta, progress)
          this.client.send({ id: message.id, type: 'reply', data: result })
        } finally { run.models.delete(message.id) }
      } else if (message.type === 'tool') {
        if (this.correcting) throw new Error('用户已纠正要求，本批剩余操作已跳过；请先采用最新要求重新规划')
        const call = toolSchema.parse(message.data)
        if (!run.tools.includes(call.name)) throw new Error('本次会话未启用此工具')
        const args = toolDefinitions[call.name].schema.parse(call.args), serialized = JSON.stringify(args), id = `${sessionId}:${call.toolCallId}`
        const previous = this.store.step(id)
        if (previous) {
          if (previous.args !== serialized || previous.step.state !== 'completed') throw new Error('该操作的结果尚不确定，请先核对桌面，不能自动重复执行')
          this.client.send({ id: message.id, type: 'reply', data: { content: [{ type: 'text', text: previous.step.result?.text || '操作已完成' }], details: previous.step.result } }); return
        }
        const step: AssistantStep = { id, taskId: run.task.id, sessionId, tool: call.name, state: 'running', label: toolDefinitions[call.name].label, origin: 'agent', startedAt: new Date().toISOString(), inputSummary: this.inputSummary(call.name, args) }
        this.store.createStep(step, serialized); this.phase('executing-tool', step.label)
        try {
          // A port with a confirmation gate (图零零's 需要确认) asks the user first; a refusal is a normal answer for the model.
          if (this.port?.confirm && call.name !== 'ask_user' && !await this.port.confirm({ tool: call.name, label: step.label, summary: step.inputSummary || '' }, run.controller.signal)) {
            const result = { text: '用户没有同意这个操作，已经取消。不要再试，直接告诉用户你没有做。' }
            this.store.saveStep({ ...step, state: 'completed', finishedAt: new Date().toISOString(), result }); this.emit(sessionId)
            this.client.send({ id: message.id, type: 'reply', data: { content: [{ type: 'text', text: result.text }], details: result } }); return
          }
          const result = call.name === 'ask_user' ? await this.ask(step, args, run.controller.signal) : await this.executeTool(call.name, args, run.controller.signal)
          this.store.saveStep({ ...step, state: 'completed', finishedAt: new Date().toISOString(), result }); this.emit(sessionId)
          this.client.send({ id: message.id, type: 'reply', data: { content: result.content || [{ type: 'text', text: result.text }], details: result } })
        } catch (error) { this.store.saveStep({ ...step, state: 'failed', finishedAt: new Date().toISOString(), result: { text: error instanceof Error ? error.message.slice(0, 500) : '工具执行失败' } }); this.emit(sessionId); throw error }
      }
    } catch (error) {
      this.record('error', '助手调用未完成', { stage: message.type, taskId: run.task.id, cancelled: run.controller.signal.aborted })
      this.client.send({ id: message.id, type: 'reply', error: error instanceof z.ZodError ? '工具或模型参数不符合契约' : error instanceof Error ? error.message.slice(0, 500) : '本地调用失败' })
    }
  }
  private inputSummary(name: keyof typeof toolDefinitions, args: unknown) {
    if(piTools.includes(name as any))return (args as any).command || (args as any).path || (args as any).pattern || name
    if (name.startsWith('workspace_')) return (args as { path?: string; query?: string }).query || (args as { path?: string }).path || '工作区根目录'
    if (name.startsWith('browser_')) return name === 'browser_open' ? JSON.stringify(args) : name === 'browser_read' ? '读取网页内容与控件' : '操作当前会话网页'
    if (name === 'file_write') return toolDefinitions.file_write.schema.parse(args).name
    if (name === 'file_read') { const input = toolDefinitions.file_read.schema.parse(args); return `第 ${input.page} 页 · 从第 ${input.offset + 1} 字符读取` }
    if (name === 'ask_user') return toolDefinitions.ask_user.schema.parse(args).question
    if (name === 'files_list' || name === 'task_plan') return toolDefinitions[name].label
    if (name === 'assets_search') return toolDefinitions.assets_search.schema.parse(args).query || '最近的图片与视频'
    if (name === 'wallpaper_apply') { const input = toolDefinitions.wallpaper_apply.schema.parse(args), snapshot = this.core.snapshot(); return `${snapshot.assets.find(asset => asset.id === input.assetId)?.name || '素材已不可用'} → ${input.scope === 'display' ? snapshot.displays.find(display => display.id === input.displayId)?.name || '屏幕已断开' : input.scope === 'span' ? '跨屏延展' : '全部屏幕'}` }
    return name === 'generation_status' ? '最近的视频任务' : '显示器与壁纸设置'
  }
  private async sessionDirectory(id: string) { const path=join(this.root,'workspaces',id); await mkdir(path,{recursive:true}); return path }
  private async executeTool(name: keyof typeof toolDefinitions, args: unknown, signal: AbortSignal): Promise<AssistantResult> {
    if(name==='games_list'){toolDefinitions.games_list.schema.parse(args);if(!this.port?.games)throw Error('当前会话未配置游戏启动');return{text:JSON.stringify(this.port.games.list())}}
    if(name==='play_action'){const input=toolDefinitions.play_action.schema.parse(args);const action=this.port?.actions?.list().find(a=>a.id===input.action);if(!action)throw Error('没有这个动作');this.port!.actions!.play(action.id);return{text:'正在做动作：'+action.label}}
    if(name==='game_launch'){const input=toolDefinitions.game_launch.schema.parse(args);if(!this.port?.games)throw Error('当前会话未配置游戏启动');const game=this.port.games.list().find(g=>g.id===input.id);if(!game)throw Error('游戏不在你的配置名单中，请先在设置添加');signal.throwIfAborted();await this.port.beforeAction?.('好，我来帮你打开'+game.name.slice(0,60)+'。',signal);signal.throwIfAborted();return this.port.games.launch(input.id,signal)}
    if(piTools.includes(name as any)) {
      const result=await this.client.request('native-tool',this.active!.task.sessionId,{name,args},this.active!.task.id) as {content: NonNullable<AssistantResult['content']>;details?:any;isError?:boolean}
      const text=result.content.filter(block=>block.type==='text').map(block=>block.text).join('\n'); if(result.isError)throw new Error(text)
      return {text,content:result.content,version:1,capturedAt:new Date().toISOString(),payload:{kind:'terminal',command:(args as any).command || (args as any).path || name,output:terminalText(text),tool:name}}
    }
    signal.throwIfAborted()
    const sessionId = this.active!.task.sessionId
    if (name.startsWith('browser_')) {
      const browser = this.port?.browser; if (!browser) throw new Error('网页组件不可用，请使用桌面应用')
      if (name === 'browser_open') {
        const input = toolDefinitions.browser_open.schema.parse(args)
        const target = 'fileId' in input ? await this.files.browserTarget(sessionId, input.fileId) : 'url' in input ? input : { root: this.active!.task.workspace?.root || await this.sessionDirectory(sessionId), path: input.path }
        const page = await browser.open(sessionId, target, signal); return toolResult(page, browserText(page))
      }
      if (name === 'browser_action') { const page = await browser.action(sessionId, toolDefinitions.browser_action.schema.parse(args), signal); return toolResult(page, browserText(page)) }
      const result = await browser.read(sessionId, toolDefinitions.browser_read.schema.parse(args).screenshot, signal), text = browserText(result.page)
      return { ...toolResult(result.page, text), ...(result.image ? { content: [{ type: 'text' as const, text }, { type: 'image' as const, data: result.image, mimeType: 'image/jpeg' }] } : {}) }
    }
    if (name.startsWith('workspace_')) {
      const binding = this.active!.task.workspace; if (!binding) throw new Error('请先选择一个工作区')
      if (name === 'workspace_list') { const input = toolDefinitions.workspace_list.schema.parse(args), result = await this.workspaces.list(binding, input.path, undefined, false, signal); return toolResult({ kind: 'workspace', ...result }, JSON.stringify(result)) }
      if (name === 'workspace_search') { const input = toolDefinitions.workspace_search.schema.parse(args), result = await this.workspaces.list(binding, input.path, input.query, input.content, signal); return toolResult({ kind: 'workspace', ...result }, JSON.stringify(result)) }
      if (name === 'workspace_read') { const input = toolDefinitions.workspace_read.schema.parse(args), result = await this.workspaces.read(binding, input.path, input.offset); return toolResult({ kind: 'workspace', workspaceId: binding.id, path: input.path, excerpt: result.text }, JSON.stringify(result)) }
      const input = name === 'workspace_edit' ? toolDefinitions.workspace_edit.schema.parse(args) : toolDefinitions.workspace_write.schema.parse(args)
      const result = 'version' in input ? await this.workspaces.write(binding, input.path, '', input.version, input, signal) : await this.workspaces.write(binding, input.path, input.text, undefined, undefined, signal)
      return toolResult({ kind: 'workspace', ...result }, JSON.stringify({ ...result, before: undefined, after: undefined, text: '文件已真实保存；以下版本号用于后续读取核对' }))
    }
    if (name === 'files_list') { const files = this.store.files(sessionId); return toolResult({ kind: 'files', files }, JSON.stringify(files)) }
    if (name === 'file_read') { const input = toolDefinitions.file_read.schema.parse(args), result = await this.files.read(sessionId, input.fileId, input.page, input.offset, input.limit); return toolResult({ kind: 'files', files: [result.file], excerpt: result.text }, JSON.stringify(result)) }
    if (name === 'file_write') { const input = toolDefinitions.file_write.schema.parse(args), file = await this.files.write(sessionId, input.name, input.text, input.previousId); return toolResult({ kind: 'files', files: [file] }, `已保存真实文件 ${JSON.stringify(file)}`) }
    if (name === 'task_plan') { const input = toolDefinitions.task_plan.schema.parse(args); return toolResult({ kind: 'plan', steps: input.steps }, JSON.stringify(input.steps)) }
    if (name === 'ask_user') throw new Error('提问必须通过任务状态管理')
    if (name === 'desktop_status') return toolResult(desktopPayload(this.core.snapshot()), JSON.stringify(this.desktopStatus()))
    if (name === 'assets_search') {
      const { query } = toolDefinitions.assets_search.schema.parse(args)
      const matches = this.core.snapshot().assets.filter(asset => asset.kind !== 'audio' && asset.name.toLocaleLowerCase().includes(query.toLocaleLowerCase())), assets = matches.slice(0, 24).map(assetReference)
      return toolResult({ kind: 'assets', query, total: matches.length, assets }, JSON.stringify(assets.map(({ thumbnail, ...asset }) => asset)))
    }
    if (name === 'generation_status') {
      const snapshot = this.core.snapshot(), jobs = snapshot.generationJobs.slice(0, 10).map(({ id, projectId, state, progress, stage, updatedAt, outputAssetId, error, input }) => ({ id, projectId, state, progress, stage, updatedAt, outputAssetId, error, name: snapshot.generationProjects.find(record => record.project.id === projectId)?.project.name || '生成任务', durationSeconds: input && 'durationSeconds' in input ? input.durationSeconds : undefined, resolution: input && 'resolution' in input ? input.resolution : undefined }))
      return toolResult({ kind: 'generation', jobs }, JSON.stringify(jobs))
    }
    const input = toolDefinitions.wallpaper_apply.schema.parse(args), before = this.core.snapshot()
    const asset = before.assets.find(asset => asset.id === input.assetId && asset.kind !== 'audio'), display = before.displays.find(display => display.id === input.displayId)
    if (!asset || !display) throw new Error('目标素材或显示器不存在，请重新查询')
    await this.port?.beforeAction?.('好，我来帮你把桌面换成'+asset.name.slice(0,60)+'。',signal)
    signal.throwIfAborted()
    const reply = await this.core.request({ type: 'wallpaper.apply', assetId: asset.id, displayId: display.id, scope: input.scope, fit: input.fit })
    if (!reply.ok) throw new Error(reply.error)
    const after = this.core.snapshot(), applied = input.scope === 'display' ? after.settings.wallpaperAssignments.some(item => item.displayId === display.id && item.assetId === asset.id) : after.settings.wallpaperId === asset.id
    if (!applied || after.settings.wallpaperLayout !== (input.scope === 'display' ? 'per-display' : input.scope) || after.settings.wallpaperFit !== input.fit || !after.displays.some(item => item.id === display.id)) throw new Error('壁纸设置未取得预期回读，请核对桌面')
    const displays = (input.scope === 'display' ? [display] : after.displays).map(({ id, name }) => ({ id, name }))
    return toolResult({ kind: 'wallpaper', asset: assetReference(asset), displays, scope: input.scope, fit: after.settings.wallpaperFit, status: after.wallpaperStatus }, `已应用“${asset.name}”到${input.scope === 'display' ? display.name : input.scope === 'span' ? '跨屏桌面' : '全部屏幕'}，适配方式 ${after.settings.wallpaperFit}。${after.wallpaperStatus}`, { assetId: asset.id, displayId: display.id })
  }
  private async cancel(taskId: string) {
    const run = this.active
    const cancelledSessions = new Set<string>()
    if (!this.closing) for (const session of this.store.sessions()) for (const question of this.store.questions(session.id)) if (question.taskId === taskId && question.state === 'pending') { this.store.saveQuestion({ ...question, state: 'cancelled' }); cancelledSessions.add(session.id) }
    if (!run || run.task.id !== taskId) {
      const task = this.store.task(taskId)
      if (task && cancelledSessions.size) this.store.saveTask({ ...task, phase: 'cancelled', stage: '已取消待回答任务；此前操作保留', updatedAt: new Date().toISOString() })
      for (const sessionId of cancelledSessions) this.emit(sessionId)
      return
    }
    if (run.task.phase === 'cancelling') { await run.work; return }
    run.task = { ...run.task, phase: 'cancelling', stage: '正在停止，等待当前操作清理' }; this.store.saveTask(run.task)
    // Pause messages already waiting when Stop was pressed. A new explicit send
    // during cleanup is a new intent and may start once the old lease is released.
    for(const item of this.store.queue())this.store.updateQueued(item.id,item.command,true)
    run.controller.abort(); this.client.send({ id: randomUUID(), type: 'cancel', taskId }); this.emit(run.task.sessionId)
    await run.work
  }
  private drainQueue() {
    if (this.active || this.startingQueue || this.closed || this.closing) return
    const item = this.store.queue().find(item => !item.paused)
    if (!item) return
    if (this.store.questions(item.sessionId).some(question => question.state === 'pending')) return
    this.startingQueue = true
    // Keep queued input until the task has been durably accepted. On restart a
    // surviving queue row is paused and requestId prevents a duplicate execution.
    void this.submit({ ...item.command, mode: 'now' }, true).then(() => this.store.removeQueued(item.id)).catch(() => { this.store.updateQueued(item.id, item.command, true); this.record('error', '排队消息未能开始', { stage: 'queue' }) }).finally(() => { this.startingQueue = false; this.emit(item.sessionId); if (!this.active) this.drainQueue() })
  }
  private async ask(step: AssistantStep, args: unknown, signal: AbortSignal) {
    const input = toolDefinitions.ask_user.schema.parse(args), question: AssistantQuestion = { id: randomUUID(), sessionId: step.sessionId, taskId: step.taskId, stepId: step.id, ...input, state: 'pending', tools: this.active!.tools, model: this.active!.task.model }
    this.store.saveQuestion(question); this.phase('waiting-user', '等待你的回答，回答后继续任务')
    const answer = await new Promise<string>((resolve, reject) => {
      const cancel = () => { this.questionWaiters.delete(question.id); reject(new Error('提问已中断')) }
      this.questionWaiters.set(question.id, value => { signal.removeEventListener('abort', cancel); this.questionWaiters.delete(question.id); value ? resolve(value) : reject(new Error('提问已取消')) })
      signal.addEventListener('abort', cancel, { once: true }); if (signal.aborted) cancel()
    })
    return toolResult({ kind: 'question', questionId: question.id, question: question.question, answer }, `用户回答：${answer}`)
  }
  private async answer(command: Extract<Command, { type: 'assistant.answer' }>) {
    const question = this.store.questions(command.sessionId).find(item => item.id === command.questionId)
    if (!question || question.state === 'cancelled') throw new Error('提问已失效或任务已取消')
    if (question.state === 'answered') { if (question.answer !== command.text) throw new Error('此提问已经回答'); return }
    const waiter = this.questionWaiters.get(question.id)
    if (!waiter && this.active) throw new Error('请等待当前任务结束，再继续此提问')
    this.store.saveQuestion({ ...question, state: 'answered', answer: command.text })
    if (waiter) { waiter(command.text); this.emit(command.sessionId); return }
    // After restart, continue with a new user turn; never replay the interrupted
    // tool batch. Pi remains the only conversation source.
    const step = this.store.step(question.stepId)?.step
    if (step) this.store.saveStep({ ...step, state: 'completed', finishedAt: new Date().toISOString(), result: toolResult({ kind: 'question', questionId: question.id, question: question.question, answer: command.text }, `用户回答：${command.text}`) })
    try { return await this.submit({ type: 'assistant.submit', sessionId: question.sessionId, requestId: command.requestId, text: `继续上次等待回答的任务。问题：${question.question}\n我的回答：${command.text}\n先核对已经完成的操作，不要重放。`, tools: question.tools, desktopReference: false, modelId: question.model?.id, modelRevision: question.model?.revision }) }
    catch (error) { this.store.saveQuestion(question); throw error }
  }
  async close() { this.closing = true; if (this.active) await this.cancel(this.active.task.id); await Promise.allSettled([...this.imports]); this.closed = true; clearTimeout(this.timer); await this.client.close(); await this.port?.browser?.close(); this.store.close() }
}
