import { AssistantBrowserPanel } from './assistant-browser-panel.tsx'
import { AssistantWorkbench, type DockKind } from './assistant-workbench.tsx'
import type { BrowserStatus } from '../../../../packages/contracts/browser.ts'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { ArrowUp, FolderPlus, SquarePen, ChevronRight, ChevronDown, Copy, MessageSquare, Monitor, Plus, Settings2, Square, X, ArrowUpRight, Archive, Pencil, Paperclip, FileText, FolderOpen, Search, Play, PanelRight, Check, CircleHelp, RefreshCw, CircleAlert, LoaderCircle, Globe } from 'lucide-react'
import type { Snapshot, Command } from '../../../../packages/contracts/index.ts'
import { assistantTools, type AssistantOverview, type AssistantSession, type AssistantToolName, type AssistantView, type AssistantStep, type AssistantAction, type AssistantFile, type AssistantMessage } from '../../../../packages/contracts/assistant.ts'
import { WorkspaceHeader, HeaderMore } from './ui/workspace-header.tsx'
import { Modal } from './ui/dialog.tsx'
import { MediaViewer } from './ui/media-viewer.tsx'
import brandIcon from '../../../../resources/branding/icon-128.png'
import { AssistantMessageView } from './assistant-message.tsx'
import './assistant.css'
import { ToolCard } from './assistant-tool-cards.tsx'
import { assistantConversation, activityLabel } from './assistant-timeline.ts'
import { WorkFilesPanel, QuestionPrompt, type DocumentPreview } from './assistant-task-ui.tsx'
import { Select } from './ui/select.tsx'
import { PiPanel } from './assistant-pi.tsx'
import { managedModel } from '../../../../packages/contracts/models.ts'
import { AssistantSettings, ToolOptions, WorkspaceFilesPanel } from './assistant-settings.tsx'

const terminal = (phase?: string) => !phase || ['completed', 'failed', 'cancelled', 'interrupted'].includes(phase)
type Props = { active: boolean; snapshot: Snapshot; request(command: Command, message?: string): Promise<unknown>; copyDiagnostics(): Promise<void>; onTask(id: string): void; settingsRequest: number; onDiagnostics(): void }
export function AssistantWorkspace({ active, snapshot, request, copyDiagnostics, onTask, settingsRequest, onDiagnostics }: Props) {
  const [browserTabs,setBrowserTabs]=useState<BrowserStatus[]>([])
  const [browserOwner,setBrowserOwner]=useState<string>(), previousBrowserTabs=useRef<BrowserStatus[]>([])
  const [dockKind,setDockKind]=useState<DockKind>(),[dockTabs,setDockTabs]=useState<DockKind[]>(['files'])
  useEffect(()=>{setDockTabs(tabs=>tabs.filter(kind=>kind==='files'||kind==='browser'));setDockKind(kind=>kind==='files'||kind==='browser'?kind:undefined)},[])
  const [overview, setOverview] = useState<AssistantOverview>({ sessions: [], tasks: [], ready: false, detail: '正在连接本地助手' })
  const [view, setView] = useState<AssistantView>(), [sessionId, setSessionId] = useState<string>(), [draft, setDraft] = useState('')
  const [settings, setSettings] = useState<'workspaces' | 'models' | 'tools' | 'history'>(), [newWorkspaceId, setNewWorkspaceId] = useState(''), [projectFiles, setProjectFiles] = useState<{ id: string; path?: string; sessionId?: string }>()
  useEffect(() => { if (settingsRequest) setSettings('workspaces') }, [settingsRequest])
  const menu = useRef<HTMLDivElement>(null), addButton = useRef<HTMLButtonElement>(null)
  const [modelId, setModelId] = useState(managedModel.id)
  const models = overview.models || [managedModel], model = models.find(item => item.id === modelId)
  const [collapsedProjects, setCollapsedProjects] = useState<Record<string, boolean>>({})
  const [piPanel,setPiPanel]=useState<'session'|'resources'>()
  const [tools, setTools] = useState<AssistantToolName[]>([...assistantTools])
  const [reference, setReference] = useState(false), [dialog, setDialog] = useState<'tools' | 'add' | 'rename' | 'search' | 'queue' | 'models'>(), [title, setTitle] = useState(''), [renameTarget, setRenameTarget] = useState<string>()
  const [attachments, setAttachments] = useState<AssistantFile[]>([]), [document, setDocument] = useState<DocumentPreview>(), [dragging, setDragging] = useState(false)
  const [filesOpen, setFilesOpen] = useState(false), [fileTabs, setFileTabs] = useState<AssistantFile[]>([]), [pendingFile, setPendingFile] = useState<string>()
  const [questionMode, setQuestionMode] = useState<'answer' | 'queue'>('answer'), [answers, setAnswers] = useState<Record<string, string>>({})
  const fileButton = useRef<HTMLButtonElement>(null), previousQuestion = useRef<string | undefined>(undefined)
  const [delivery, setDelivery] = useState<'queue' | 'steer'>('steer'), [search, setSearch] = useState(''), [results, setResults] = useState<{ sessionId: string; title: string; excerpt: string }[]>([]), [searched, setSearched] = useState(false)
  const [queueEdit, setQueueEdit] = useState<{ id: string; text: string }>(), picker = useRef<HTMLInputElement>(null)
  const [previewId, setPreviewId] = useState<string>(), [error, setError] = useState(''), [busy, setBusy] = useState(false), [loading, setLoading] = useState(false)
  const [nav, setNav] = useState<HTMLElement | null>(null), [unread, setUnread] = useState(false)
  const drafts = useRef(new Map<string, { text: string; reference: boolean; tools: AssistantToolName[]; attachments: AssistantFile[]; modelId: string }>())
  const selected = useRef(sessionId), selectionVersion = useRef(0), scroll = useRef<HTMLDivElement>(null), atBottom = useRef(true), composer = useRef<HTMLTextAreaElement>(null), sequence = useRef(0)
  const acting = useRef(false)
  const previewVersion = useRef(0)
  selected.current = sessionId
  const session = overview.sessions.find(item => item.id === sessionId)
  const browserTab=browserTabs.find(tab=>tab.sessionId===(browserOwner||sessionId)),browserOpen=dockKind==='browser'
  function hideBrowser(){if(browserTab)void request({type:'assistant.browser.hide',sessionId:browserTab.sessionId}).catch(cause=>setError(String(cause)))}
  function selectDock(kind:DockKind){setSettings(undefined);setDockTabs(tabs=>tabs.includes(kind)?tabs:[...tabs,kind]);setDockKind(kind);setFilesOpen(kind==='files');if(kind!=='browser')hideBrowser();else if(browserTab)void request({type:'assistant.browser.show',sessionId:browserTab.sessionId}).catch(cause=>setError(String(cause)))}
  function closeDock(){hideBrowser();setDockKind(undefined);setFilesOpen(false);fileButton.current?.focus()}
  async function ensureSession(){if(sessionId)return sessionId;saveDraft();const created=await request({type:'assistant.create',...(newWorkspaceId?{workspaceId:newWorkspaceId}:{})}) as AssistantSession;const saved=drafts.current.get('new:'+newWorkspaceId);if(saved)drafts.current.set(created.id,saved);await open(created.id);return created.id}
  async function navigateBrowser(url:string){const id=browserTab?.sessionId||await ensureSession();setBrowserOwner(id);selectDock('browser');await request({type:'assistant.browser.navigate',sessionId:id,url})}
  useEffect(()=>{if(browserTab?.shown){setDockTabs(tabs=>tabs.includes('browser')?tabs:[...tabs,'browser']);setDockKind('browser');setFilesOpen(false)}},[browserTab?.shown,sessionId])
  const workspaceId = session ? session.workspaceId || '' : newWorkspaceId
  const workspace = overview.workspaces?.find(item => item.id === workspaceId)
  function openProject(id: string, path?: string) { selectDock('files'); setProjectFiles({ id, path }); setSettings(undefined); setDialog(undefined) }
  async function selectWorkspace(id: string) { if (!sessionId) { await open(undefined, id); return } if (sessionId) { try { await request({ type: 'assistant.workspace.assign', sessionId, workspaceId: id || null }) } catch (cause) { setError(String(cause)); return } } setNewWorkspaceId(id); setProjectFiles(undefined) }
  useEffect(() => { if (dialog !== 'add') return; const close = (event: PointerEvent) => { if (!menu.current?.contains(event.target as Node) && !addButton.current?.contains(event.target as Node)) setDialog(undefined) }; window.addEventListener('pointerdown', close); menu.current?.querySelector('button')?.focus(); return () => window.removeEventListener('pointerdown', close) }, [dialog])
  const task = overview.tasks.find(item => item.sessionId === sessionId), running = !terminal(task?.phase), anyRunning = overview.tasks.some(item => !terminal(item.phase))
  const messages = view && view.sessionId === sessionId ? view.messages : [], steps = view && view.sessionId === sessionId ? view.steps : []
  const retryable = !!task && task.origin !== 'user' && (['failed','interrupted','cancelled'].includes(task.phase) || task.phase === 'completed' && steps.some(step => step.taskId === task.id && ['failed','unknown'].includes(step.state)))
  const preview = snapshot.assets.find(asset => asset.id === previewId)
  const timeline = assistantConversation(messages, steps, overview.tasks.filter(task => task.phase === 'completed').map(task => task.id))
  const pendingQuestion = view && view.sessionId === sessionId ? view.questions?.find(item => item.state === 'pending') : undefined
  const answering = !!pendingQuestion && questionMode === 'answer'
  const answer = pendingQuestion ? answers[pendingQuestion.id] || '' : ''
  const questionBlocked = !!pendingQuestion && anyRunning && (!running || task?.id !== pendingQuestion.taskId)
  const inputValue = answering ? answer : draft
  function setInput(value: string) { if (answering && pendingQuestion) setAnswers(current => ({ ...current, [pendingQuestion.id]: value })); else setDraft(value) }
  useEffect(() => { if (pendingQuestion?.id !== previousQuestion.current) { previousQuestion.current = pendingQuestion?.id; setQuestionMode('answer') } }, [pendingQuestion?.id])
  useLayoutEffect(() => { const element = composer.current; if (element) { element.style.height = 'auto'; element.style.height = Math.min(144, element.scrollHeight) + 'px' } }, [inputValue, answering, sessionId, filesOpen])
  function closeFiles() { previewVersion.current++; setPendingFile(undefined); closeDock() }
  useLayoutEffect(() => {
    const element = scroll.current
    if (!element) return
    const measure = () => element.closest<HTMLElement>('.assistant-workspace')?.style.setProperty('--assistant-scroll-gutter', Math.max(0, element.offsetWidth - element.clientWidth) + 'px')
    const observer = new ResizeObserver(measure); observer.observe(element); measure()
    return () => observer.disconnect()
  }, [])
  useLayoutEffect(() => { setNav(window.document.getElementById('workspace-navigation')) }, [])
  useEffect(() => {
    const unsubscribe = window.too.subscribe(event => {
      if(event.type==='browser'){const opened=event.tabs.find(tab=>tab.shown&&!previousBrowserTabs.current.some(old=>old.sessionId===tab.sessionId&&old.shown));previousBrowserTabs.current=event.tabs;setBrowserTabs(event.tabs);if(opened)setBrowserOwner(opened.sessionId);return}
      if (event.type !== 'assistant' || event.update.sequence <= sequence.current) return
      sequence.current = event.update.sequence; setOverview(event.update.overview)
      if (event.update.view?.sessionId === selected.current) { setView(event.update.view); if (!atBottom.current) setUnread(true) }
    })
    void request({type:'assistant.browser.status'}).then(tabs=>setBrowserTabs(tabs as BrowserStatus[])).catch(cause=>setError(String(cause)))
    void request({ type: 'assistant.list' }).then(value => { if (!sequence.current) setOverview(value as AssistantOverview) }).catch(cause => setError(String(cause)))
    return unsubscribe
  }, [])
  useEffect(() => { if (atBottom.current) scroll.current?.scrollTo({ top: scroll.current.scrollHeight }) }, [messages, steps, task?.stage])
  function saveDraft() { drafts.current.set(sessionId || `new:${newWorkspaceId}`, { text: draft, reference, tools, attachments, modelId }) }
  async function open(id?: string, newScope = '') {
    if(id!==sessionId){hideBrowser();setBrowserOwner(id);setDockKind(undefined);setFilesOpen(false)}
    setSettings(undefined); setDialog(undefined); setProjectFiles(undefined); previewVersion.current++; setDocument(undefined); setPendingFile(undefined); setFileTabs([])
    saveDraft(); const version = ++selectionVersion.current
    setNewWorkspaceId(newScope)
    const project = overview.sessions.find(item => item.id === id)?.workspaceId || newScope
    if (project) setCollapsedProjects(current => ({ ...current, [project]: false }))
    setSessionId(id); selected.current = id; setView(undefined); setError(''); setUnread(false); atBottom.current = true
    const saved = drafts.current.get(id || `new:${newScope}`); setDraft(saved?.text || ''); setModelId(saved?.modelId || overview.tasks.find(task => task.sessionId === id)?.model?.id || managedModel.id); setReference(saved?.reference || false); setAttachments(saved?.attachments || []); if (saved) setTools(saved.tools)
    if (!id) { setLoading(false); composer.current?.focus(); return }
    setLoading(true)
    try { const result = await request({ type: 'assistant.open', sessionId: id }) as AssistantView; if (selectionVersion.current === version) setView(result) }
    catch (cause) { if (selectionVersion.current === version) setError(cause instanceof Error ? cause.message : '会话加载失败') }
    finally { if (selectionVersion.current === version) setLoading(false) }
  }
  async function submit() {
    if ((!inputValue.trim() && (answering || !attachments.length)) || busy || loading || (answering && questionBlocked) || (!answering && !model)) return
    const commandText=inputValue.trim(), slash=commandText.split(/\s+/)[0]
    if(!answering&&slash.startsWith('/')) {
      if(slash==='/new'){await open();return}
      if(['/resume','/search'].includes(slash)){setDialog('search');return}
      if(slash==='/model'){setSettings('models');return}
      if(slash==='/settings'){setSettings('tools');return}
      if(slash==='/copy'){void navigator.clipboard.writeText(view?.messages.filter(m=>m.role==='assistant').at(-1)?.text||'').catch(()=>setError('复制失败，请使用消息旁的复制按钮'));return}
      if(['/help','/session','/tree','/export','/import','/fork','/clone'].includes(slash)){setPiPanel('session');return}
      if(['/reload','/skills','/extensions','/packages'].includes(slash)){setPiPanel('resources');return}
      if(slash==='/name'&&sessionId){setRenameTarget(sessionId);setTitle(commandText.slice(5).trim()||session?.title||'');setDialog('rename');return}
    }
    const operation=!answering&&commandText.startsWith('!')?{kind:'shell' as const,text:commandText.replace(/^!!?/,''),excludeFromContext:commandText.startsWith('!!')}:!answering&&slash==='/compact'?{kind:'compact' as const,text:commandText.slice(8).trim()}:undefined
    const version = selectionVersion.current, draftKey = sessionId || `new:${newWorkspaceId}`
    setBusy(true); setError(''); atBottom.current = true
    try {
      if (answering && pendingQuestion) {
        await request({ type: 'assistant.answer', questionId: pendingQuestion.id, sessionId: pendingQuestion.sessionId, text: answer.trim(), requestId: crypto.randomUUID() })
        setAnswers(current => { const next = { ...current }; delete next[pendingQuestion.id]; return next })
        return
      }
      let id = sessionId
      if (!id) { const created = await request({ type: 'assistant.create', workspaceId: workspaceId || undefined }) as AssistantSession; id = created.id; if (selectionVersion.current === version) { setSessionId(id); selected.current = id } }
      await request({ type: 'assistant.submit', sessionId: id, requestId: crypto.randomUUID(), operation, text: draft.trim() || '请查看这些附件。', tools: model?.tools ? tools : [], modelId: model!.id, modelRevision: model!.revision, desktopReference: reference, attachments: attachments.map(file => file.id), mode: pendingQuestion ? 'queue' : anyRunning ? operation ? 'queue' : canSteer ? delivery : 'queue' : 'now' })
      drafts.current.delete(draftKey)
      if (selectionVersion.current === version) { setDraft(''); setReference(false); setAttachments([]) }
    } catch (cause) { if (selectionVersion.current === version) setError(cause instanceof Error ? cause.message : '发送失败') }
    finally { setBusy(false); if (selectionVersion.current === version) composer.current?.focus() }
  }
  async function stop() { if (!task || terminal(task.phase)) return; try { await request({ type: 'assistant.cancel', taskId: task.id }) } catch (cause) { setError(String(cause)) } }
  async function retry() {
    if (!task || !terminal(task.phase) || task.origin === 'user' || acting.current || busy || anyRunning) return
    acting.current = true; setBusy(true); setError(''); const version = selectionVersion.current
    try { await request({type:'assistant.retry',sessionId:task.sessionId,taskId:task.id,requestId:crypto.randomUUID()}) }
    catch (cause) { if (version === selectionVersion.current) setError(cause instanceof Error ? cause.message : '重试未能开始') }
    finally { acting.current = false; setBusy(false) }
  }
  async function act(step: AssistantStep, action: AssistantAction) {
    if (acting.current || anyRunning || busy) return
    acting.current = true; setBusy(true); const version = selectionVersion.current
    try { await request({ type: 'assistant.act', sessionId: step.sessionId, requestId: crypto.randomUUID(), sourceStepId: step.id, action }) }
    catch (cause) { if (version === selectionVersion.current) setError(cause instanceof Error ? cause.message : '卡片操作未完成') }
    finally { acting.current = false; setBusy(false) }
  }
  async function rename() { const id = renameTarget || sessionId; if (!id || !title.trim()) return; try { await request({ type: 'assistant.rename', sessionId: id, title: title.trim() }); setDialog(undefined) } catch (cause) { setError(String(cause)) } }
  async function archive(id = sessionId) { if (!id) return; try { await request({ type: 'assistant.archive', sessionId: id }); if (id === sessionId) await open() } catch (cause) { setError(String(cause)) } }
  async function importFiles(files: File[]) {
    if (busy || !files.length) return
    setBusy(true); setError(''); const version = selectionVersion.current
    try {
      if (files.length + attachments.length > 12) throw new Error('每次最多引用 12 份资料')
      let id = sessionId
      if (!id) { const created = await request({ type: 'assistant.create', workspaceId: workspaceId || undefined }) as AssistantSession; id = created.id; if (version === selectionVersion.current) { setSessionId(id); selected.current = id } }
      for (const file of files) {
        if (!file.size || file.size > 10 * 1024 * 1024) throw new Error('每份附件须在 10 MB 以内')
        const base64 = await new Promise<string>((resolve, reject) => { const reader = new FileReader(); reader.onerror = () => reject(new Error('文件读取失败')); reader.onload = () => resolve(String(reader.result).split(',')[1]); reader.readAsDataURL(file) })
        const added = await request({ type: 'assistant.import', sessionId: id, name: file.name, base64 }) as AssistantFile
        if (version === selectionVersion.current) setAttachments(current => [...current, added])
      }
      if (version === selectionVersion.current) { setDialog(undefined); if (anyRunning) setDelivery('queue') }
    } catch (cause) { console.error('助手附件导入未完成', { stage: 'attachment' }); if (version === selectionVersion.current) setError(cause instanceof Error ? cause.message : '附件导入失败') }
    finally { setBusy(false); if (picker.current) picker.current.value = '' }
  }
  async function openFile(file: AssistantFile, action: 'preview' | 'reveal' | 'run', page = 1, offset = 0) {
    if (action === 'reveal' || action === 'run') {
      try { await request({ type: 'assistant.file', sessionId: file.sessionId, fileId: file.id, action }) }
      catch (cause) { setError(cause instanceof Error ? cause.message : '文件定位失败') }
      return
    }
    selectDock('files')
    const version = ++previewVersion.current
    setProjectFiles(undefined); setFilesOpen(true); setPendingFile(file.id); setDialog(undefined)
    setFileTabs(current => current.some(item => item.id === file.id) ? current : [...current.slice(-5), file])
    try {
      const value = await request({ type: 'assistant.file', sessionId: file.sessionId, fileId: file.id, action, page, offset })
      if (version === previewVersion.current) setDocument(value as DocumentPreview)
    } catch (cause) { if (version === previewVersion.current) setError(cause instanceof Error ? cause.message : '文件打开失败') }
    finally { if (version === previewVersion.current) setPendingFile(undefined) }
  }
  function selectFile(file?: AssistantFile) {
    if (file) { void openFile(file, 'preview'); return }
    previewVersion.current++; setPendingFile(undefined); setDocument(undefined)
  }
  function closeFileTab(id: string) {
    setFileTabs(current => current.filter(file => file.id !== id))
    if (id === document?.file.id || id === pendingFile) selectFile()
  }
  async function fork(message: AssistantMessage) {
    if (!sessionId) return
    setBusy(true)
    try { const created = await request({ type: 'assistant.fork', sessionId, messageId: message.id }) as AssistantSession; await open(created.id); if (message.role === 'user') setDraft(message.text) }
    catch (cause) { setError(String(cause)) } finally { setBusy(false) }
  }
  async function queueAction(id: string, action: 'remove' | 'resume' | 'up' | 'edit', text?: string) {
    try { await request({ type: 'assistant.queue', id, action, text }); if (action === 'edit') setDialog(undefined) } catch (cause) { setError(String(cause)) }
  }
  const canSteer = running && (!task?.model || task.model.id === modelId) && !['preparing', 'compacting', 'cancelling', 'waiting-user'].includes(task!.phase) && !attachments.length
  const sendLabel = answering ? '继续' : overview.tasks.some(item=>item.phase==='cancelling') ? '停止后发送' : anyRunning || (pendingQuestion && !answering) ? canSteer && delivery === 'steer' && !pendingQuestion ? '补充发送' : '排队发送' : '发送'
  const sendHint = answering ? '回答当前问题并继续任务' : sendLabel === '停止后发送' ? '等待当前任务清理完成后自动发送，不恢复先前暂停的消息' : sendLabel === '补充发送' ? '当前操作结束后接收补充要求' : sendLabel === '排队发送' ? '当前任务完成后开始下一条消息' : '发送给所选模型'
  const inputIssue = answering && questionBlocked ? '其他任务正在进行，结束后即可回答' : !answering && !model ? '请选择模型' : !answering && !model?.vision && attachments.some(file => file.image) ? '此模型未启用看图，请切换视觉模型' : ''
  const visibleProjects = overview.workspaces?.filter(item => !item.archived || item.id === workspaceId) || []
  const projectIds = new Set(visibleProjects.map(item => item.id))
  const recentSessions = overview.sessions.filter(item => !item.workspaceId || !projectIds.has(item.workspaceId))
  const sessionLink = (item: AssistantSession) => <div className={`assistant-session-row ${item.id === sessionId ? 'active' : ''}`} data-session-id={item.id} key={item.id}><button className={item.id === sessionId ? 'active' : ''} aria-current={item.id === sessionId ? 'page' : undefined} title={item.title} onClick={() => void open(item.id)}><span>{item.title}</span></button>{overview.tasks.some(task => task.sessionId === item.id && !terminal(task.phase)) && <span className="assistant-session-status" role="status" aria-label="正在处理" title="正在处理"><LoaderCircle size={12}/></span>}<HeaderMore compact label={`会话操作 ${item.title}`}><button role="menuitem" onClick={() => { setRenameTarget(item.id); setTitle(item.title); setDialog('rename') }}><Pencil size={14}/>重命名</button><button role="menuitem" disabled={overview.tasks.some(task => task.sessionId === item.id && !terminal(task.phase))} onClick={() => void archive(item.id)}><Archive size={14}/>归档</button></HeaderMore></div>
  const input = <div className={`assistant-composer-wrap ${dragging ? 'dragging' : ''}`} onDragOver={event => { if (event.dataTransfer.types.includes('Files')) { event.preventDefault(); setDragging(true) } }} onDragLeave={event => { if (!event.currentTarget.contains(event.relatedTarget as Node)) setDragging(false) }} onPaste={event => { const images = [...event.clipboardData.items].filter(item => item.kind === 'file' && item.type.startsWith('image/')).map(item => item.getAsFile()).filter((file): file is File => !!file); if (images.length) { event.preventDefault(); if (answering) setQuestionMode('queue'); void importFiles(images) } }} onDrop={event => { if (answering) setQuestionMode('queue'); event.preventDefault(); setDragging(false); void importFiles([...event.dataTransfer.files]) }}>
      {!answering && <div className="assistant-workspace-scope"><Select leadingIcon={<FolderOpen size={13}/>} title="选择这段会话使用的工作区" aria-label="当前工作区" value={workspaceId} disabled={busy || anyRunning || !!pendingQuestion || !!overview.queue?.length} onChange={event => event.target.value === '__new__' ? setSettings('workspaces') : void selectWorkspace(event.target.value)}><option value="">临时会话</option>{overview.workspaces?.filter(item => !item.archived || item.id === workspaceId).map(item => <option key={item.id} value={item.id}>{item.name}{item.archived ? ' · 已归档' : item.writable ? '' : ' · 只读'}</option>)}<option value="__new__">管理工作区…</option></Select>{workspace && <button className="text-button" disabled={workspace.archived} onClick={() => openProject(workspace.id)}>查看文件</button>}
      </div>}
    <div className="assistant-composer">
      {answering && pendingQuestion?.model?.location === 'remote' && <div className="assistant-route-note">回答将继续发送给远程模型 · {pendingQuestion.model.name}</div>}
      {!answering && model?.location === 'remote' && <div className="assistant-route-note">远程 · {model.name} · {new URL(model.baseUrl).host}，发送会话上下文、所附图片与工具结果</div>}
      {answering && pendingQuestion && <QuestionPrompt question={pendingQuestion} answer={answer} disabled={busy || questionBlocked} select={value => { setAnswers(current => ({ ...current, [pendingQuestion.id]: value })); composer.current?.focus() }}/>}
      {pendingQuestion && <div className="assistant-question-mode"><span>{answering ? '选择上方选项，或在下方补充回答' : '这条消息将在回答问题后执行'}</span><button className="text-button" onClick={() => { setQuestionMode(answering ? 'queue' : 'answer'); composer.current?.focus() }}>{answering ? '先写下一条' : '返回回答问题'}</button></div>}
      {!answering && !!attachments.length && <div className="assistant-attachments">{attachments.map(file => <div className="assistant-attachment" key={file.id}><button className="assistant-attachment-preview" aria-label={`预览附件 ${file.name}`} onClick={() => void openFile(file, 'preview')}>{file.image ? <img src={file.image.thumbnail} alt=""/> : <FileText size={13}/>}<span title={file.name}>{file.name}</span></button><button className="icon-button" aria-label={`移除引用 ${file.name}`} onClick={() => setAttachments(current => current.filter(item => item.id !== file.id))}><X size={12}/></button></div>)}</div>}
      {!answering && reference && <div className="assistant-reference"><Monitor size={13}/><span>当前桌面状态</span><button className="icon-button" aria-label="移除桌面引用" onClick={() => setReference(false)}><X size={12}/></button></div>}
      <textarea ref={composer} aria-label="发送给图零零" title="Enter 发送 · Shift + Enter 换行" placeholder={answering ? '补充你的回答…' : running ? '补充要求，或安排下一件事…' : '说说你想做什么…'} value={inputValue} maxLength={answering ? 4000 : 12000} onChange={event => setInput(event.target.value)} onKeyDown={event => { if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) { event.preventDefault(); void submit() } }}/>


      <div className="assistant-composer-actions">
            {!answering && <><div className="assistant-add-control">{dialog === 'add' && <div ref={menu} className="assistant-add-menu" role="menu" aria-label="添加参考" onKeyDown={event => { if (event.key === 'Escape') { setDialog(undefined); addButton.current?.focus() } if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) { event.preventDefault(); const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')], index = buttons.indexOf(window.document.activeElement as HTMLButtonElement); buttons[event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (index + (event.key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length]?.focus() } }}><button role="menuitem" disabled={busy} onClick={() => picker.current?.click()}><Paperclip size={15}/>添加文件资料</button><button role="menuitem" disabled={!workspaceId} onClick={() => openProject(workspaceId)}><FolderOpen size={15}/>查看工作区文件</button><button role="menuitem" aria-label="引用当前桌面状态" onClick={() => { setReference(true); setDialog(undefined); composer.current?.focus() }}><Monitor size={15}/>引用当前桌面状态</button><p>每份文件最多 10 MB。支持图片、文字与文字型 PDF。</p></div>}<button ref={addButton} className="icon-button" aria-label="添加参考" title="添加文件或桌面参考" disabled={busy} onClick={() => setDialog(dialog === 'add' ? undefined : 'add')}><Plus size={17}/></button></div><button className="text-button" disabled={!model?.tools} title={model?.tools ? '选择本次工具' : '此模型未启用工具调用'} onClick={() => setDialog('tools')}><Settings2 size={15}/><span>工具</span></button></>}
        {answering ? <span className="assistant-model">回答后继续任务</span> : <div className="assistant-model-picker"><Select title={model ? `${model.name} · ${model.location === 'remote' ? '远程接口' : '本机推理'}` : '选择模型'} aria-label="助手模型" value={modelId} onChange={event => event.target.value === '__manage__' ? setSettings('models') : setModelId(event.target.value)}>{!model && <option value={modelId}>请选择可用模型</option>}{models.map(item => <option key={item.id} value={item.id}><span>{item.id === managedModel.id ? item.name.replace(' · 内置', '') : item.name}</span><span className="assistant-model-detail"> · {item.id === managedModel.id ? '内置 · ' : ''}{item.location === 'remote' ? '远程' : '本机'}</span></option>)}<option value="__manage__">管理模型…</option></Select></div>}

        <div className="assistant-submit-actions">
        {(running || pendingQuestion) && <button className="assistant-send" disabled={busy || task?.phase === 'cancelling'} aria-label="停止助手" title="停止助手" onClick={() => pendingQuestion ? void request({ type: 'assistant.cancel', taskId: pendingQuestion.taskId }).catch(cause => setError(String(cause))) : void stop()}><Square size={13}/></button>}
        <div className="assistant-submit-group">
        <button title={`${sendHint} · Enter 发送，Shift + Enter 换行`} className={`primary assistant-send ${answering ? 'is-answer' : ''}`} aria-label={answering ? '回答并继续' : '发送消息'} disabled={(!inputValue.trim() && (answering || !attachments.length)) || busy || loading || !overview.ready || (answering && questionBlocked) || (!answering && (!model || (!model.vision && attachments.some(file => file.image))))} onClick={() => void submit()}><span>{sendLabel}</span><ArrowUp size={15}/></button>
        {anyRunning && !pendingQuestion && <Select className="assistant-send-mode" aria-label="消息发送方式" title={canSteer ? '选择补充当前任务或排队发送' : '当前任务暂不能补充，新消息会排队'} value={canSteer ? delivery : 'queue'} disabled={busy} onChange={event => setDelivery(event.target.value as 'steer' | 'queue')}><option value="steer" disabled={!canSteer}>补充当前任务</option><option value="queue">排队下一条</option></Select>}
        </div>
        </div>
      </div>
    </div>
    {inputIssue && <div className="assistant-input-hint" role="status">{inputIssue}</div>}
  </div>
  return <section className="assistant-workspace" hidden={!active} aria-label="图零零助手" onKeyDown={event => { if (event.key === 'Escape' && filesOpen) { event.stopPropagation(); closeFiles() } }}>
    <input ref={picker} type="file" hidden multiple accept=".pdf,.txt,.md,.csv,.json,.png,.jpg,.jpeg,.webp,.html,.htm,.css,.js,.mjs,.cjs,.jsx,.ts,.tsx,.py,.ps1,.sh,.yaml,.yml,.xml,.svg,.sql" onChange={event => void importFiles([...event.target.files || []])}/>
    <WorkspaceHeader active={active} title={<strong>{settings ? "助手设置" : `${workspace?.name ? workspace.name + " / " : ""}${session?.title || "图零零"}`}</strong>} actions={<>
      <button ref={fileButton} className="text-button" aria-label="工作文件" title="工作面板：文件和浏览器" aria-pressed={!!dockKind} onClick={() => dockKind ? closeDock() : selectDock('files')}><PanelRight size={14}/>面板</button>
      <button className="primary" disabled={running} aria-label="新会话" onClick={() => void open(undefined, workspaceId)}><Plus size={14}/>新会话</button>
      <HeaderMore><button role="menuitem" onClick={()=>setPiPanel('session')}>会话与上下文</button><button role="menuitem" onClick={()=>setPiPanel('resources')}>Skills 与扩展</button><button role="menuitem" aria-label="搜索会话" onClick={() => setDialog('search')}><Search size={14}/>搜索会话</button><button role="menuitem" disabled={!session} aria-label="重命名会话" onClick={() => { setRenameTarget(sessionId); setTitle(session?.title || ''); setDialog('rename') }}><Pencil size={14}/>重命名会话</button><button role="menuitem" disabled={!session || running} aria-label="归档会话" onClick={() => void archive()}><Archive size={14}/>归档会话</button></HeaderMore>
    </>}/>
    {active && nav && createPortal(<div className="assistant-navigation">
      <div className="assistant-nav-shortcuts"><button aria-label="新建临时会话" onClick={() => void open()}><Plus size={14}/><span>新会话</span></button><button aria-label="侧栏搜索会话" onClick={() => setDialog('search')}><Search size={14}/><span>搜索会话</span></button></div>
      <div className="assistant-navigation-scroll">
        <div className="studio-nav-heading">项目<button className="assistant-add-project" aria-label="管理工作区" title="添加与管理项目" onClick={() => setSettings('workspaces')}><FolderPlus size={13}/><span>添加</span></button></div>
        <div className="assistant-project-tree">{visibleProjects.map(item => { const sessions = overview.sessions.filter(session => session.workspaceId === item.id), collapsed = !!collapsedProjects[item.id]; return <section className="assistant-project-group" data-workspace-id={item.id} key={item.id}>
          <div className="assistant-project-heading"><button title={item.name} aria-expanded={!collapsed} aria-controls={`project-sessions-${item.id}`} onClick={() => setCollapsedProjects(current => ({ ...current, [item.id]: !collapsed }))}>{collapsed ? <ChevronRight size={12}/> : <ChevronDown size={12}/>}<FolderOpen size={14}/><span>{item.name}{item.archived ? ' · 已归档' : ''}</span></button><button className="icon-button assistant-project-compose" disabled={item.archived} aria-label={`在项目 ${item.name} 中新建会话`} title="在此项目中新建会话" onClick={() => void open(undefined, item.id)}><SquarePen size={14}/></button></div>
          <div id={`project-sessions-${item.id}`} className="assistant-history assistant-project-sessions" hidden={collapsed}>{sessions.map(sessionLink)}{!sessions.length && <p>还没有会话</p>}</div>
        </section>})}</div>
        {!visibleProjects.length && <p className="assistant-nav-empty">用项目组织会话和文件</p>}
        <div className="studio-nav-heading">最近</div><div className="assistant-history assistant-recent-sessions">{recentSessions.map(sessionLink)}{!recentSessions.length && <p>未归属项目的会话显示在这里</p>}</div>
      </div>
    </div>, nav)}
    <div hidden={!!settings} className={`assistant-stage ${dockKind ? 'dock-open' : ''}`}><div className="assistant-chat-pane">
    <div className="assistant-scroll" ref={scroll} onScroll={() => { const element = scroll.current!; atBottom.current = element.scrollHeight - element.scrollTop - element.clientHeight < 80; if (atBottom.current) setUnread(false) }}>
      {!sessionId ? <div className="assistant-welcome"><div className="assistant-welcome-brand"><img src={brandIcon} alt="图零零"/><span>图零零 · 你的本地助手</span></div><h1>把眼前的事，交给我。</h1><p>整理资料、挑选壁纸，或继续一个未完成的想法。</p>{input}<div className="assistant-suggestions">{[['看看我的桌面', '帮我查看当前显示器和壁纸状态'], ['找一张壁纸', '素材库有哪些可以用作壁纸的图片？'], ['整理一份资料', '我想根据资料整理一份总结，请先等我添加文件。']].map(([label, prompt]) => <button key={label} onClick={() => { setDraft(prompt); composer.current?.focus() }}>{label}<ArrowUpRight size={13}/></button>)}</div>{overview.sessions.length > 0 && <div className="assistant-recent"><span>继续上次的事</span>{overview.sessions.slice(0, 2).map(item => <button key={item.id} onClick={() => void open(item.id)}><MessageSquare size={14}/><strong>{item.title}</strong><small>{new Date(item.updatedAt).toLocaleDateString()}</small><ArrowUpRight size={13}/></button>)}</div>}</div> : <div className="assistant-conversation">
        {loading && <p className="assistant-muted">正在载入会话…</p>}
        {!loading && messages.length === 0 && <p className="assistant-muted">从一条消息开始。</p>}
        {timeline.map(entry => {
          if (entry.kind === 'activity') {
            return <details className="assistant-activity" key={entry.id}><summary><ChevronDown size={13}/><Check size={14}/><span>{activityLabel(entry.steps)}</span></summary><div>{entry.steps.map(step => <ToolCard key={step.id} step={step} snapshot={snapshot} blocked={busy || anyRunning} act={act} preview={setPreviewId} onTask={onTask} copyDiagnostics={copyDiagnostics} openWorkspaceFile={openProject} showBrowser={() => { if (sessionId) void request({type:'assistant.browser.show',sessionId}).catch(cause=>setError(String(cause))) }} openFile={(file, action) => void openFile(file, action)}/>)}</div></details>
          }
          if (entry.kind === 'step') {
            const question = view?.questions?.find(question => question.stepId === entry.step.id && question.state === 'pending')
            if (question) return <div className="assistant-question-receipt" key={question.id}><CircleHelp size={15}/><span>等待你的回答</span><button className="text-button" onClick={() => { setQuestionMode('answer'); composer.current?.focus() }}>前往回答<ArrowUpRight size={13}/></button></div>
            return <ToolCard key={entry.id} step={entry.step} snapshot={snapshot} blocked={busy || anyRunning} act={act} preview={setPreviewId} onTask={onTask} copyDiagnostics={copyDiagnostics} openWorkspaceFile={openProject} showBrowser={() => { if (sessionId) void request({type:'assistant.browser.show',sessionId}).catch(cause=>setError(String(cause))) }} openFile={(file, action) => void openFile(file, action)}/>
          }
          const message = entry.message
          return <AssistantMessageView key={entry.id} message={message} files={view?.files || []} blocked={busy || anyRunning} streaming={running && task?.id === message.taskId} retry={message.role==='assistant' && message.id===messages.findLast(item=>item.role==='assistant')?.id && message.taskId===task?.id && task?.phase==='completed' && task.origin!=='user' && !pendingQuestion ? ()=>void retry() : undefined} open={file => void openFile(file, 'preview')} fork={message => void fork(message)} report={setError}>{entry.artifacts?.map(step => <ToolCard key={step.id} step={step} snapshot={snapshot} blocked={busy || anyRunning} act={act} preview={setPreviewId} onTask={onTask} copyDiagnostics={copyDiagnostics} openWorkspaceFile={openProject} showBrowser={() => { if (sessionId) void request({type:'assistant.browser.show',sessionId}).catch(cause=>setError(String(cause))) }} openFile={(file, action) => void openFile(file, action)}/>)}</AssistantMessageView>
        })}
        {task && <div className={`assistant-turn-status ${task.phase} ${retryable ? 'can-retry' : ''}`} role="status">
          {retryable ? <>
            <div className="assistant-failure-heading"><CircleAlert size={16}/><strong>{task.phase === 'cancelled' ? '任务已停止' : task.phase === 'interrupted' ? '任务已中断' : '这次任务未完成'}</strong></div>
            <p>{task.error || (task.phase === 'completed' ? '部分工具没有完成，可以重试继续处理。' : task.stage)}</p>
            <div className="assistant-retry-actions"><button disabled={busy || anyRunning || !overview.ready || !!pendingQuestion} onClick={() => void retry()}><RefreshCw size={14}/>重试</button><button className="text-button" onClick={() => void copyDiagnostics()}><Copy size={13}/>复制诊断</button></div>
            <small>保留已有结果 · 沿用 {task.model?.name || '原任务模型'}{task.model?.location === 'remote' ? ` · 远程 ${models.find(item=>item.id===task.model?.id)?.baseUrl || ''}` : ''}</small>
          </> : task.phase !== 'completed' && task.phase !== 'waiting-user' && <><span>{task.stage}</span>{task.error && <p>{task.error}</p>}{['failed','interrupted'].includes(task.phase) && <button className="text-button" onClick={() => void copyDiagnostics()}><Copy size={13}/>复制诊断</button>}</>}
        </div>}
      </div>}
      {(error || !overview.ready) && <div className="assistant-error" role="alert"><span>{error || overview.detail}</span><button onClick={() => void copyDiagnostics()}><Copy size={13}/>复制诊断</button>{error && <button className="icon-button" aria-label="关闭助手错误" onClick={() => setError('')}><X size={13}/></button>}</div>}
    </div>
    {sessionId && <div className="assistant-bottom">{unread && <button className="assistant-latest" onClick={() => { atBottom.current = true; scroll.current?.scrollTo({ top: scroll.current.scrollHeight }); setUnread(false) }}>回到最新消息<ChevronDown size={13}/></button>}{!!overview.queue?.length && <div className="assistant-queue" aria-label="消息队列">{overview.queue.map(item => <div key={item.id}><strong>{item.paused ? '已暂停' : '排队中'}</strong><button className="queue-text" title={item.text} onClick={() => { setQueueEdit({ id: item.id, text: item.text }); setDialog('queue') }}>{item.sessionId !== sessionId ? `${overview.sessions.find(session => session.id === item.sessionId)?.title || '其他会话'} · ` : ''}{item.text}</button>{item.paused && <button className="icon-button" aria-label="继续排队消息" onClick={() => void queueAction(item.id, 'resume')}><Play size={12}/></button>}<button className="icon-button" aria-label="前移排队消息" onClick={() => void queueAction(item.id, 'up')}><ArrowUp size={12}/></button><button className="icon-button" aria-label="删除排队消息" onClick={() => void queueAction(item.id, 'remove')}><X size={12}/></button></div>)}</div>}{input}</div>}
    </div>
    <AssistantWorkbench active={dockKind} tabs={dockTabs} select={selectDock} close={closeDock}>
      <div className="assistant-dock-surface" hidden={dockKind!=='files'}>
        {projectFiles ? <WorkspaceFilesPanel key={projectFiles.id} id={projectFiles.id} sessionId={projectFiles.sessionId} name={overview.workspaces?.find(item => item.id === projectFiles.id)?.name || "会话目录"} path={projectFiles.path} request={request} close={() => setProjectFiles(undefined)} report={setError} copyDiagnostics={copyDiagnostics}/> : sessionId ? <WorkFilesPanel files={view?.files || []} tabs={fileTabs} preview={document} pending={pendingFile} busy={busy || loading} close={closeFiles} select={selectFile} closeTab={closeFileTab} open={(file, action) => void openFile(file, action)} add={() => picker.current?.click()} browse={()=>setProjectFiles({id:workspaceId||sessionId,sessionId:workspaceId?undefined:sessionId})} folder={() => { void request({ type: 'assistant.folder', sessionId }).catch(cause => setError(String(cause))) }} load={(page, offset) => document && void openFile(document.file, 'preview', page, offset)}/> : <div className="assistant-workbench-empty"><FolderOpen size={24}/><strong>会话文件</strong><span>开始对话后，资料和生成的文件会出现在这里。</span></div>}
      </div>
      <div className="assistant-dock-surface" hidden={dockKind!=='browser'}><AssistantBrowserPanel tab={browserTab} visible={browserOpen&&active&&!settings} request={request} navigate={navigateBrowser} close={closeDock} report={setError}/></div>
    </AssistantWorkbench>
    </div>
    {piPanel && <PiPanel initial={piPanel} sessionId={sessionId} locked={anyRunning} request={request} compact={async()=>{if(!sessionId||!model)throw Error('请先选择会话和模型');await request({type:'assistant.submit',sessionId,requestId:crypto.randomUUID(),text:'/compact',operation:{kind:'compact',text:''},tools:[],modelId:model.id,modelRevision:model.revision,desktopReference:false})}} close={()=>setPiPanel(undefined)} open={open} copyDiagnostics={copyDiagnostics}/>}
    {settings && <AssistantSettings key={settings} initial={settings} overview={{...overview,models:overview.models?.map(profile=>({...profile,status:snapshot.localAIModels?.find(status=>status.model===profile.model)||profile.status}))}} localAI={snapshot.localAI} tools={tools} changeTools={setTools} workspace={workspace} request={request} close={() => setSettings(undefined)} copyDiagnostics={copyDiagnostics} openWorkspace={openProject} openSkills={() => setPiPanel('resources')} openDiagnostics={onDiagnostics}/>}
    {dialog === 'tools' && <Modal className="assistant-dialog" title="本次对话的工具" onClose={() => setDialog(undefined)}><ToolOptions tools={tools} change={setTools} workspace={workspace}/></Modal>}

    {dialog === 'search' && <Modal className="assistant-dialog assistant-search-dialog" title="搜索会话" onClose={() => setDialog(undefined)}><form className="assistant-search-form" onSubmit={event => { event.preventDefault(); setBusy(true); void request({ type: 'assistant.search', query: search }).then(value => { setResults(value as typeof results); setSearched(true) }).catch(cause => setError(String(cause))).finally(() => setBusy(false)) }}><input autoFocus aria-label="搜索历史正文" placeholder="搜索标题或对话内容" maxLength={200} value={search} onChange={event => { setSearch(event.target.value); setSearched(false) }}/><button disabled={!search.trim() || busy}>搜索</button></form><div className="assistant-search-results" onKeyDown={event => { if (["ArrowDown", "ArrowUp"].includes(event.key)) { event.preventDefault(); const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")], index = buttons.indexOf(window.document.activeElement as HTMLButtonElement); buttons[(index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length]?.focus() } }}>{results.map(result => <button key={result.sessionId} onClick={() => { setDialog(undefined); void open(result.sessionId) }}><strong>{result.title}</strong><small>{result.excerpt}</small></button>)}{searched && !results.length && <p>没有找到匹配内容。</p>}<small>搜索最近 200 个未归档会话的已保存正文。</small></div>{error && <div className="assistant-inline-error" role="alert"><span>{error}</span><button onClick={() => void copyDiagnostics()}>复制诊断</button></div>}</Modal>}
    {dialog === 'queue' && queueEdit && <Modal className="assistant-dialog" title="编辑排队消息" onClose={() => setDialog(undefined)}><form className="assistant-tool-options" onSubmit={event => { event.preventDefault(); void queueAction(queueEdit.id, 'edit', queueEdit.text) }}><textarea aria-label="排队消息内容" value={queueEdit.text} maxLength={12000} onChange={event => setQueueEdit({ ...queueEdit, text: event.target.value })}/><footer><button type="button" onClick={() => setDialog(undefined)}>取消</button><button className="primary" disabled={!queueEdit.text.trim()}>保存修改</button></footer></form>{error && <div className="assistant-inline-error" role="alert"><span>{error}</span><button onClick={() => void copyDiagnostics()}>复制诊断</button></div>}</Modal>}
    {dialog === 'rename' && <Modal className="assistant-dialog" title="重命名会话" onClose={() => setDialog(undefined)}><form className="assistant-tool-options" onSubmit={event => { event.preventDefault(); void rename() }}><input autoFocus aria-label="会话名称" value={title} maxLength={80} onChange={event => setTitle(event.target.value)}/><footer><button type="button" onClick={() => setDialog(undefined)}>取消</button><button className="primary" disabled={!title.trim()}>保存名称</button></footer></form>{error && <div className="assistant-inline-error" role="alert"><span>{error}</span><button onClick={() => void copyDiagnostics()}>复制诊断</button></div>}</Modal>}
    {preview && <MediaViewer asset={preview} assets={snapshot.assets} request={request} onClose={() => setPreviewId(undefined)}/>}

  </section>
}
