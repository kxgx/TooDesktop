import { SettingsPage, type SettingsSection } from './settings-page.tsx'
import { TulingChatPage } from './tuling-chat.tsx'
import { CharactersPage } from './characters-page.tsx'
import { AssetPicker } from './asset-picker.tsx'
import { syncCustomOutfits, wardrobeOutfits } from '../../../../packages/core/character-catalog.ts'
import { TeachActionDialog } from './teach-action.tsx'
import { TulingVoicePlayer } from './tuling-voice-player.tsx'
import { SetupWizard, useSetupNeeded } from './setup-wizard.tsx'
import { DesktopLibrary } from './desktop-library.tsx'
import type { CharacterSection } from './character-editor.tsx'
import {MusicPrompt,useBlockingSurface} from './music-mode.tsx'
import { DesktopPlayer } from './desktop-player.tsx'
import { TaskCenter } from './task-center.tsx'
import { GuidedTours, TourButton } from './guided-tour.tsx'
// 2026-10-22：按用户要求暂时停用图零零助手，保留组件及历史数据。
// import { AssistantWorkspace } from './assistant-workspace.tsx'
// import { MessageSquare } from 'lucide-react'
import { MediaViewer } from './ui/media-viewer.tsx'
import { Select } from './ui/select.tsx'
import { useEffect, useRef, useState } from 'react'
import { MessageCircleHeart, UsersRound, Download, Upload, AlertTriangle, ChevronRight, ListChecks, ArrowRight, ArrowUpRight, Check, Clapperboard, Copy, FileText, Film, FolderOpen, Image, ListVideo, Monitor, Moon, Sun, Pause, Play, Plus, Search, Settings2, SlidersHorizontal, Trash2, Volume2, Workflow, X } from 'lucide-react'
import type { Asset, Command, EventDraft, EventPackageResult, PublishedEvent, Settings, Snapshot, WallpaperDisplay, WallpaperLayout } from '../../../../packages/contracts/index.ts'
import { actionNames, createAction, motionPresetName, sortedActions } from '../../../../packages/events/animation.ts'
import brandIcon from '../../../../resources/branding/icon-128.png'
import { Editor } from './editor.tsx'
import { EventNavigation, NewEventDialog } from './event-library.tsx'
import { useAppearance, type Appearance } from './appearance.ts'
import { GenerationCanvas } from './generation-workspace.tsx'
import { GenerationAttentionNotice } from './ui/generation-attention.tsx'
import { friendlyAssetName } from './asset-name.ts'

const seconds = (ms: number) => (ms / 1000).toFixed(1)
const timeLabel = (ms: number) => `00:${String(Math.round(ms / 1000)).padStart(2, '0')}`
type Page = 'chat' | 'characters' | 'wallpapers' | 'tuling' | 'events' | 'editor' | 'generation' | 'assistant' | 'settings'
const pageTitles: Record<Page, string> = { chat: '聊天', characters: '角色', tuling: '角色', wallpapers: '我的壁纸', events: '演出工作室', editor: '演出工作室', generation: 'AI 创作', assistant: '助手', settings: '设置' }
type Notice = { message: string; diagnostic: boolean; go?: { label: string; page: Page } }

function EventTiming({ revision }: { revision: PublishedEvent }) {
  return <div className="event-timing" aria-label="动作分布">{sortedActions(revision.spec.actions).map(a => <span key={a.id} className={a.kind === 'icons-fall' ? 'motion' : a.kind.includes('icons') ? 'icons' : 'windows'} style={{ left: `${a.atMs / revision.spec.durationMs * 100}%` }} title={`${actionNames[a.kind]} · ${seconds(a.atMs)} 秒`}/>)}<i/></div>
}

export function App() {
  const appearance = useAppearance({ scaleUi: true })
  const openedEditor = useRef(false)
  const editorNavigation = useRef<(() => Promise<boolean>) | undefined>(undefined)
  const [newEvent, setNewEvent] = useState(false)
  const [snapshot, setSnapshot] = useState<Snapshot>(), [page, setPage] = useState<Page>('tuling')
  const [selected, setSelected] = useState<string>(), [filter, setFilter] = useState('all'), [query, setQuery] = useState('')
  const [notice, setNotice] = useState<Notice>(), [pending, setPending] = useState(false), [draft, setDraft] = useState<EventDraft>(), [settingsSection, setSettingsSection] = useState<SettingsSection>('companion')
  const [eventFailure, setEventFailure] = useState<string>()
  const [diagnosticBusy, setDiagnosticBusy] = useState(false), [diagnosticCopied, setDiagnosticCopied] = useState(false)
  // const [assistantSettingsRequest, setAssistantSettingsRequest] = useState(0)
  const [mediaPreview, setMediaPreview] = useState<Asset>()
  /** Where the settings page should open: 'h3' = the local video generation setup (from AI 创作 → 准备模型). */
  const [settingsFocus, setSettingsFocus] = useState<'h3'>()
  /** TooDesktop model packs dropped anywhere in the window: imported on Settings → 模型. */
  const [droppedPacks, setDroppedPacks] = useState<string[]>()
  /** Shared asset library flows: pick a video for 图零零's day, name a new chat action. */
  const [pickFor, setPickFor] = useState<'tuling'>(), [teach, setTeach] = useState<Asset>()
  const pendingRequests = useRef(0)
  /** The page as the window-wide drop handler sees it (registered once). */
  const pageRef = useRef<Page>('tuling'); pageRef.current = page
  /** What the window-wide drop handler (registered once) calls: replaced every render, so it sees current state. */
  const dropMedia = useRef<(paths: string[]) => void>(() => {}), dropPacks = useRef<(paths: string[]) => void>(() => {})
  const [taskFocus, setTaskFocus] = useState<string>();
  const [showTasks, setShowTasks] = useState(false), [generationVisited, setGenerationVisited] = useState(false)
  /** A project to show in AI 创作 (a character asked for one of her videos). */
  const [generationOpen, setGenerationOpen] = useState<{ id: string; nonce: number }>()
  /** First start (or 设置 → 重新运行配置向导): the setup wizard takes the whole window until finished or skipped. */
  const setupNeeded = useSetupNeeded()
  /** The 打碟 invitation never covers a dialog or a wizard (it shows once they close). */
  const blockingSurface = useBlockingSurface()
  /** R025: a manual check (tray → 检查更新) shows 设置 → 关于与诊断 with its result. */
  // const [assistantVisited, setAssistantVisited] = useState(false)
  // useEffect(() => { if (page === 'assistant') setAssistantVisited(true) }, [page])
  useEffect(() => { if (page === 'generation') setGenerationVisited(true) }, [page])
  useEffect(() => {
    // Drops that no drop zone took: a model pack (zip) goes to Settings → 模型; pictures and videos are imported
    // (on 桌面 also added to the current outfit); other files get a plain 「不是支持的格式」.
    const over = (e: DragEvent) => { if (!e.defaultPrevented && e.dataTransfer?.types.includes('Files')) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy' } }
    const drop = (e: DragEvent) => {
      if (e.defaultPrevented || !e.dataTransfer?.files.length) return
      e.preventDefault()
      const zips = [...e.dataTransfer.files].map(f => window.too.filePath(f)).filter(p => /\.zip$/i.test(p))
      if (zips.length) dropPacks.current(zips)
      // Everything else goes to the import, which takes pictures (any common format) and videos and names what it cannot take.
      const media = [...e.dataTransfer.files].map(f => window.too.filePath(f)).filter(p => p && !/\.zip$/i.test(p))
      if (media.length) dropMedia.current(media)
    }
    document.addEventListener('dragover', over); document.addEventListener('drop', drop)
    return () => { document.removeEventListener('dragover', over); document.removeEventListener('drop', drop) }
  }, [])
  const [eventView, setEventView] = useState<'published' | 'drafts'>('published')
  useEffect(() => {
    let previousEvent: Snapshot['event'] | undefined
    function receive(next: Snapshot) {
      // Observe every IPC transition, including those React batches into one render.
      // Dismissal never alters the coordinator's failure state or diagnostic history.
      if (next.event.phase !== 'failed') setEventFailure(undefined)
      else if (previousEvent?.phase !== 'failed' || previousEvent.error !== next.event.error) {
        setEventFailure(next.event.error || '演出未能完成，请查看诊断信息。')
      }
      previousEvent = next.event
      setSnapshot(next)
    }
    void window.too.request({ type: 'snapshot' }).then(reply => {
      if (reply.ok) receive(reply.data as Snapshot)
      else setNotice({ message: reply.error, diagnostic: true })
    })
    return window.too.subscribe(event => {
      if (event.type === 'snapshot') receive(event.snapshot)
      else if (event.type === 'notice') setNotice({ message: event.message, diagnostic: true })
    })
  }, [])
  useEffect(() => { if (notice) { const timer = setTimeout(() => setNotice(undefined), notice.diagnostic ? 15000 : 7000); return () => clearTimeout(timer) } }, [notice])
  async function request(command: Command, message = '') {
    pendingRequests.current++; setPending(true)
    try { const reply = await window.too.request(command); if (!reply.ok) throw new Error(reply.error); if (message) setNotice({ message, diagnostic: false }); return reply.data }
    catch (error) { setNotice({ message: error instanceof Error ? error.message : String(error), diagnostic: true }); throw error }
    finally { pendingRequests.current--; setPending(pendingRequests.current > 0) }
  }
  function run(command: Command, message = '') { void request(command, message).catch(() => {}) }
  /** The outfit the wardrobe shows: the active character's selected one, else its first (as 桌面 displays it). */
  function shownOutfit() {
    const outfits = wardrobeOutfits(snapshot?.characters?.active ?? 'tuling')
    return outfits.find(o => o.id === snapshot?.desktop.selectedOutfitId) ?? outfits[0]
  }
  async function addToTuling(assets: Asset[], outfit = shownOutfit()) {
    if (!outfit) { setNotice({ message: '当前角色还没有装扮，请先在衣橱中添加装扮', diagnostic: false, go: { label: '去添加', page: 'tuling' } }); return }
    await request({ type: 'desktop.library.add', assetIds: assets.map(a => a.id), outfitId: outfit.id })
    setNotice({ message: `已加入当前装扮（${outfit.name}）`, diagnostic: false, go: { label: '去看看', page: 'tuling' } })
  }
  /** Pictures and videos dropped on the window: into the library, and on 桌面 into the outfit shown there too. */
  async function importDropped(paths: string[]) {
    const outfit = pageRef.current === 'tuling' ? shownOutfit() : undefined, taken = paths.slice(0, 50)   // decided when dropped
    try {
      const assets = await request({ type: 'assets.import', paths: taken }) as Asset[]
      if (!assets.length) { setNotice({ message: '没有可导入的图片或视频', diagnostic: false }); return }
      if (outfit) await addToTuling(assets, outfit)
      else setNotice({ message: `已导入 ${assets.length} 个文件${paths.length > taken.length ? `（一次最多 ${taken.length} 个）` : ''}`, diagnostic: false, go: { label: '查看', page: 'wallpapers' } })
    } catch { /* request shows the error */ }
  }
  dropMedia.current = paths => void importDropped(paths)
  dropPacks.current = zips => void window.too.tuling({ type: 'model-pack-probe', paths: zips }).then(r => { if (r.ok && r.packs?.length) { setDroppedPacks(r.packs); openSettings('models') } })
  async function importWallpapers() { try { await request({ type: 'assets.import' }) } catch { /* request shows the error */ } }
  async function transferEvent(source?: 'draft' | 'published', id?: string) {
    try {
      const result = await request(source && id ? { type: 'event.package.export', source, id } : { type: 'event.package.import' }) as EventPackageResult
      if (result.cancelled) return
      if (!source) { setEventView(result.source === 'published' ? 'published' : 'drafts'); setPage('events') }
      setNotice({ message: source ? `“${result.name}”已导出，作品包包含编排与引用素材。` : `已导入“${result.name}”，${result.source === 'published' ? '可直接播放或继续编辑' : '可在草稿中继续编辑'}。`, diagnostic: false })
    } catch { /* request reports the shared diagnostic error. */ }
  }
  async function copyDiagnostics() {
    if (diagnosticBusy) return
    setDiagnosticBusy(true); setDiagnosticCopied(false)
    try {
      const reply = await window.too.request({ type: 'app.copy-diagnostics' })
      if (!reply.ok) throw new Error(reply.error)
      setDiagnosticCopied(true); setNotice({ message: '诊断信息已复制，可以直接粘贴给开发者。', diagnostic: false })
    } catch (error) { setNotice({ message: `复制诊断信息失败：${error instanceof Error ? error.message : String(error)}`, diagnostic: true }) }
    finally { setDiagnosticBusy(false) }
  }
  async function leaveEditor() { return page !== 'editor' || !editorNavigation.current || await editorNavigation.current() }
  function goPage(next: Page) { void leaveEditor().then(ready => { if (ready) { setShowTasks(false); setPage(next) } }) }
  /** R027: 人设与记忆 now belong to each character — they open her own settings on the home page. */
  const [characterOpen, setCharacterOpen] = useState<{ section: CharacterSection; nonce: number }>()
  // Links such as 「去设置当前角色的声音」 open the active character's own settings.
  useEffect(() => {
    const open = (e: Event) => { const section = (e as CustomEvent<CharacterSection>).detail; setCharacterOpen({ section, nonce: Date.now() }); goPage('tuling') }
    // 「去设置」 under 说需求，AI 帮你写 when there is no chat model yet.
    const settings = (e: Event) => openSettings((e as CustomEvent<SettingsSection>).detail)
    // R027 创建角色 → 开始聊天.
    const go = (e: Event) => { const next = (e as CustomEvent<Page>).detail; if (next === 'chat' || next === 'tuling') goPage(next) }
    window.addEventListener('too:character-settings', open); window.addEventListener('too:open-settings', settings); window.addEventListener('too:page', go)
    return () => { window.removeEventListener('too:character-settings', open); window.removeEventListener('too:open-settings', settings); window.removeEventListener('too:page', go) }
  }, []) // eslint-disable-line react-hooks/exhaustive-deps
  function openSettings(section: SettingsSection) { if (section === 'persona') { setCharacterOpen({ section: 'card', nonce: Date.now() }); goPage('tuling'); return } setSettingsSection(section); goPage('settings') }
  async function edit(spec?: EventDraft) {
    if (spec?.id === draft?.id && page === 'editor') return
    if (!await leaveEditor()) return
    if (!spec) { setNewEvent(true); return }
    const fresh = await request({ type: 'snapshot' }) as Snapshot
    const saved = fresh.drafts.find(record => record.spec.id === spec.id)?.spec
    setDraft(structuredClone(saved || spec)); setPage('editor')
  }
  async function createEvent(name: string, asset?: Asset) {
    const spec: EventDraft = { id: crypto.randomUUID(), name, assetId: asset?.id || null, durationMs: Math.max(500, asset?.durationMs || 8000), actions: [createAction('show-desktop', 0)], fit: 'cover', muted: true }
    await request({ type: 'draft.save', spec })
    setNewEvent(false); setDraft(spec); setPage('editor')
  }
  useEffect(() => {
    if (!openedEditor.current && new URLSearchParams(location.search).has('editor') && snapshot?.published.some(r => r.spec.actions.some(a => a.kind === 'icons-fall'))) {
      openedEditor.current = true
      const recent = snapshot.published.find(r => r.spec.actions.some(a => a.kind === 'icons-fall'))!
      edit(snapshot.drafts.find(d => d.spec.id === recent.spec.id)?.spec || recent.spec)
    }
  }, [snapshot])
  function editAsset(asset: Asset) { edit({id:crypto.randomUUID(),name:friendlyAssetName(asset),assetId:asset.id,durationMs:Math.max(500,asset.durationMs||8000),actions:[createAction('show-desktop',0)],fit:'cover',muted:true}) }
  // The user's own outfits come with every snapshot; mirror them (with their picture URLs) into the catalog.
  if (snapshot) syncCustomOutfits(snapshot.desktop.customOutfits, id => snapshot.assets.find(a => a.id === id)?.url ?? '')
  if (!snapshot) return <div className="loading"><div className="wordmark"><img src={brandIcon} alt=""/><span>TooDesktop</span></div><p>正在载入工作区…</p></div>
  // First launch unpacks the built-in outfits: a full window wait, so nothing half-ready can be clicked.
  if (snapshot.eventPackage?.builtin) { const percent = Math.round(snapshot.eventPackage.progress * 100); return <div className="loading first-run" role="status" aria-live="polite" aria-label="首次启动准备">
    <div className="wordmark"><img src={brandIcon} alt=""/><span>TooDesktop</span></div>
    <strong>第一次打开，正在准备图零零</strong>
    <div className="first-run-progress"><progress aria-label="准备进度" max={1} value={snapshot.eventPackage.progress}/><b>{percent}%</b></div>
    <p>正在解开内置的装扮和视频，通常需要几分钟。<br/>准备好后会自动进入，请不要关闭窗口。</p>
  </div> }
  if (setupNeeded === undefined) return <div className="loading"><div className="wordmark"><img src={brandIcon} alt=""/><span>TooDesktop</span></div><p>正在载入工作区…</p></div>
  if (setupNeeded) return <SetupWizard snapshot={snapshot} request={request}/>
  const busy = ['preparing', 'running', 'restoring'].includes(snapshot.event.phase)
  const published = snapshot.published.filter((r, i, all) => all.findIndex(v => v.spec.id === r.spec.id) === i)
  const healthy = snapshot.event.phase !== 'failed' && snapshot.health.every(h => h.status === 'ready')
  return <div className={`app-shell ${page === 'editor' ? 'editing' : page === 'generation' ? 'generating' : ''}`}>
    <header className="appbar" inert={showTasks || !!mediaPreview}>
      <button className="wordmark" aria-label="TooDesktop 首页" onClick={() => goPage('tuling')}><img src={brandIcon} alt=""/><span>TooDesktop</span><i/></button>
      <div className="studio-breadcrumb"><div id="workspace-title">{page !== 'editor' && page !== 'generation' && page !== 'assistant' && <strong>{pageTitles[page]}</strong>}</div></div>
      <div className="appbar-actions">
        <div id="workspace-actions">{page==='wallpapers'&&<button className="primary" disabled={pending} onClick={()=>void importWallpapers()}><Upload size={14}/>导入壁纸</button>}{page === 'events' && <><button className="text-button" aria-label="导入作品包" disabled={pending || !!snapshot.eventPackage} onClick={() => void transferEvent()}><Upload size={14}/>导入作品包</button><button className="primary" onClick={() => edit()}><Plus size={14}/>新建演出</button></>}</div>
        <div className="appbar-tools" role="group" aria-label="界面与运行设置"><TourButton/><label className="appearance-control" title="界面主题">{appearance.resolved === 'dark' ? <Moon size={14}/> : <Sun size={14}/>}<Select aria-label="界面主题" value={appearance.preference} onChange={event => appearance.change(event.target.value as Appearance)}><option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option></Select></label><button aria-label="运行状态" title={healthy ? '运行正常' : '有需要处理的问题'} className="status-button" onClick={() => openSettings('about')}><i className={`status-mark ${healthy ? '' : 'warning'}`}/><Settings2 size={14}/></button></div>
      </div>
    </header>
    <aside className="studio-sidebar" inert={showTasks || !!mediaPreview}><nav aria-label="主导航">
      <button title="角色" className={`nav-item ${page === 'tuling' ? 'active' : ''}`} onClick={() => goPage('tuling')}><UsersRound size={16}/><span>角色</span></button>
      <button title="聊天" className={`nav-item ${page === 'chat' ? 'active' : ''}`} onClick={() => goPage('chat')}><MessageCircleHeart size={16}/><span>聊天</span></button>
      <button title="我的壁纸" className={`nav-item ${page === 'wallpapers' ? 'active' : ''}`} onClick={() => goPage('wallpapers')}><Monitor size={16}/><span>我的壁纸</span></button>
      <button title="AI 创作" className={`nav-item ${page === 'generation' ? 'active' : ''}`} onClick={() => goPage('generation')}><Workflow size={16}/><span>AI 创作</span></button>
      <button title="演出工作室" className={`nav-item ${page === 'events' || page === 'editor' ? 'active' : ''}`} onClick={() => goPage('events')}><Clapperboard size={16}/><span>演出工作室</span></button>
    </nav><div className="studio-secondary" id="workspace-navigation">
      {page === 'editor' && <EventNavigation snapshot={snapshot} currentId={draft?.id} library={false} onLibrary={() => goPage('events')} onNew={() => void edit()} onEdit={spec => void edit(spec)}/>}
    </div><div className="studio-sidebar-bottom"><button onClick={() => { setTaskFocus(undefined); setShowTasks(true) }}><ListChecks size={15}/><span>任务中心</span><small>{snapshot.generationJobs.filter(job => !['succeeded','cancelled','failed'].includes(job.state)).length || ''}</small></button><button className={page === 'settings' ? 'active' : ''} onClick={() => openSettings(settingsSection)}><Settings2 size={15}/><span>设置</span>{!healthy && <i className="settings-dot" aria-label="有需要处理的问题"/>}</button></div></aside>

    <main inert={showTasks || !!mediaPreview} className={`workspace ${page === 'assistant' ? 'assistant-page' : page === 'editor' ? 'editor-workspace' : page === 'generation' ? 'generation-workspace' : ''}`}>
      {busy && <div className="event-banner"><span className="live-indicator"/><div><strong>{snapshot.event.name}</strong><span>{({ preparing: '准备媒体', running: '演出进行中', restoring: '恢复桌面' } as Record<string, string>)[snapshot.event.phase]} · {seconds(snapshot.event.currentMs || 0)} / {seconds(snapshot.event.durationMs || 0)} 秒</span></div><button onClick={() => run({ type: 'event.cancel' })}>结束演出<X size={14}/></button></div>}
      {(page === 'wallpapers' || page === 'tuling') && <DesktopLibrary key={page} mode={page==='tuling'?'tuling':'wallpaper'} openCharacter={characterOpen} snapshot={snapshot} pending={pending} run={run} request={request} onPreview={setMediaPreview} onEdit={spec=>void edit(spec)} onAddVideo={()=>setPickFor('tuling')}/>}
      {page === 'events' && <div className="events-page"><header className="page-heading"><div><div className="section-kicker">桌面演出 <span>{String(published.length).padStart(2, '0')}</span></div><h1>演出工作室<span className="heading-stop"/></h1><p>把视频、窗口和图标动作编排到同一条时间线。</p></div></header><div className="events-toolbar"><div className="tabs" role="tablist" aria-label="演出版本"><button data-view="published" role="tab" aria-selected={eventView === 'published'} className={eventView === 'published' ? 'selected' : ''} onClick={() => setEventView('published')}>已发布<span>{published.length}</span></button><button data-view="drafts" role="tab" aria-selected={eventView === 'drafts'} className={eventView === 'drafts' ? 'selected' : ''} onClick={() => setEventView('drafts')}>草稿<span>{snapshot.drafts.length}</span></button></div>{snapshot.eventPackage ? <div className="event-package-progress" role="status"><span>{snapshot.eventPackage.builtin ? `首次启动，正在准备内置内容 ${Math.round(snapshot.eventPackage.progress * 100)}%` : snapshot.eventPackage.stage}</span><progress aria-label={snapshot.eventPackage.builtin ? '内置内容准备进度' : '作品包进度'} max={1} value={snapshot.eventPackage.progress}/>{!snapshot.eventPackage.builtin && <button className="text-button" onClick={() => run({type:'event.package.cancel'})}>取消</button>}</div> : <span>{eventView === 'published' ? '每次播放使用最新发布版本' : '草稿修改不会改变已发布的演出'}</span>}</div>
        {eventView === 'published' ? <section className="event-list" aria-label="已发布的演出">{published.map((revision, index) => { const asset = snapshot.assets.find(a => a.id === revision.spec.assetId), actions = sortedActions(revision.spec.actions), motion = actions.find(a => a.kind === 'icons-fall'); return <article className="event-row" key={revision.revisionId}><span className="row-index">{String(index + 1).padStart(2, '0')}</span><button className="event-cover" aria-label={`编辑 ${revision.spec.name}`} onClick={() => edit(revision.spec)}><img src={asset?.thumbnail} alt={revision.spec.name}/><span><SlidersHorizontal size={15}/>编辑演出</span></button><div className="event-copy"><div className="event-meta"><span>版本 {revision.revision}</span><span>{revision.spec.actions.length} 个动作</span></div><h2>{revision.spec.name}</h2><p>{motion ? `${seconds(motion.atMs)} 秒开始${motionPresetName(motion.motion)}${motion.settleAtBottom ? '并留在底部' : ''}` : actions.length ? [...new Set(actions.map(a => a.kind === 'hide-icons' ? '立即隐藏图标' : actionNames[a.kind]))].join(' · ') : '仅播放视频'}</p><EventTiming revision={revision}/><div className="event-start-note">{actions.some(a=>a.kind==='show-desktop') ? seconds(actions.find(a=>a.kind==='show-desktop')!.atMs)+' 秒显示桌面' : '按剧本直接播放'}<span>结束后保持窗口状态</span></div></div><div className="event-duration"><strong>{seconds(revision.spec.durationMs)}</strong><span>秒</span></div><div className="event-actions"><button className="event-play" disabled={busy || pending || !snapshot.health.find(h => h.id === 'native' && h.status === 'ready')} onClick={() => run({ type: 'event.trigger', revisionId: revision.revisionId, revealDesktop: false })}><Play size={14}/>播放演出</button><div className="event-secondary-actions"><button className="text-button" onClick={() => edit(revision.spec)}>编辑<ArrowUpRight size={12}/></button><button className="text-button" aria-label={`导出作品 ${revision.spec.name}`} title="导出此发布版本及全部引用素材" disabled={pending || !!snapshot.eventPackage} onClick={() => void transferEvent('published', revision.revisionId)}><Download size={12}/>导出</button></div></div></article> })}{!published.length && <div className="empty-state"><Clapperboard size={30}/><h3>创建第一场桌面演出</h3><p>选择视频，再为桌面动作安排时间。</p><button className="primary" onClick={() => edit()}>新建演出<Plus size={15}/></button></div>}</section> : <section className="draft-list" aria-label="演出草稿"><div className="draft-table-heading"><span>作品名称</span><span>动作 / 时长</span><span>最后保存</span><span/></div>{snapshot.drafts.map((record, index) => <div className="draft-row" key={record.spec.id}><button className="draft-title" onClick={() => edit(record.spec)}><span className="row-index">{String(index + 1).padStart(2, '0')}</span><ListVideo size={18}/><strong>{record.spec.name || '未命名演出'}</strong></button><span>{record.spec.actions.length} 个动作 · {seconds(record.spec.durationMs)} 秒</span><time>{new Date(record.updatedAt).toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })}</time><div><button className="text-button" aria-label={`导出草稿 ${record.spec.name || '未命名演出'}`} title="导出当前草稿及全部引用素材" disabled={pending || !!snapshot.eventPackage} onClick={() => void transferEvent('draft', record.spec.id)}><Download size={12}/>导出</button><button className="icon-button" aria-label="删除草稿" title="删除草稿" onClick={() => run({ type: 'draft.delete', id: record.spec.id })}><Trash2 size={15}/></button><button className="text-button" onClick={() => edit(record.spec)}>继续编辑<ArrowRight size={15}/></button></div></div>)}{!snapshot.drafts.length && <div className="empty-state"><ListVideo size={28}/><h3>还没有草稿</h3><p>编辑器会自动保存你的编排。</p><button onClick={() => edit()}>新建演出<Plus size={15}/></button></div>}</section>}
        <div className="event-footnote"><span><Monitor size={14}/>在桌面层播放 · 剧本控制鼠标</span><span>Ctrl + Alt + Esc 结束演出</span></div>
      </div>}
      <TulingVoicePlayer/>
      {page === 'chat' && <TulingChatPage onSettings={section => openSettings(section)}/>}
      {page === 'characters' && <CharactersPage snapshot={snapshot} request={request} onBuiltinSettings={() => openSettings('persona')} onOpenGeneration={id => { setGenerationOpen({ id, nonce: Date.now() }); goPage('generation') }}/>}
      {page === 'settings' && <SettingsPage snapshot={snapshot} request={request} focus={settingsFocus} onFocused={() => setSettingsFocus(undefined)} packs={droppedPacks} onPacks={() => setDroppedPacks(undefined)} section={settingsSection} onSection={setSettingsSection} appearance={appearance.preference} onAppearance={appearance.change} copyDiagnostics={copyDiagnostics} diagnosticBusy={diagnosticBusy}/>}
      {page === 'editor' && draft && <Editor key={draft.id} initial={draft} onNavigationGuard={guard => { editorNavigation.current = guard }} assets={snapshot.assets} request={request} onChange={setDraft} pending={pending || busy} onImport={() => run({ type: 'assets.import' })} onBack={() => setPage('events')}/>}
      {/* 暂时停用：{assistantVisited && <AssistantWorkspace active={page === 'assistant'} snapshot={snapshot} request={request} copyDiagnostics={copyDiagnostics} settingsRequest={assistantSettingsRequest} onDiagnostics={() => setShowHealth(true)} onTask={id => { setTaskFocus(id); setShowTasks(true) }}/>} */}
      {generationVisited && <GenerationCanvas open={generationOpen} onWallpaper={asset=>request({type:'desktop.play',mode:'wallpaper',item:{kind:'asset',id:asset.id},autoPlay:false},'已设为桌面')} onTuling={asset=>addToTuling([asset])} onTeach={setTeach} active={page === 'generation'} blocked={showTasks || !!mediaPreview} onSettings={() => { setSettingsFocus('h3'); openSettings('models') }} onEdit={editAsset} records={snapshot.generationProjects} assets={snapshot.assets} jobs={snapshot.generationJobs} runtime={snapshot.h3Runtime} request={request} pending={pending}/>}
    </main>
    {(page === 'wallpapers' || page === 'tuling') && <DesktopPlayer key={page} mode={page==='tuling'?'tuling':'wallpaper'} snapshot={snapshot} pending={pending} run={run} request={request} inert={showTasks||!!mediaPreview}/>}
    <footer className="app-footer" inert={showTasks || !!mediaPreview}>
      {page === 'generation' ? <div id="workspace-status"/> : <><button title="打开本地数据文件夹" onClick={() => run({type:'app.open-data'})}><i className="status-mark"/>本地工作区</button><span>{page === 'editor' ? '仅预览 · 不操作桌面' : `${snapshot.displays.length} 个显示器`}</span><span className="studio-version">TooDesktop · {__APP_VERSION__}</span></>}
      {eventFailure && <div className="event-failure-status">
        <AlertTriangle size={13} aria-hidden="true"/>
        <span role="alert" title={`演出已终止：${eventFailure}`}>演出已终止：{eventFailure}</span>
        <button onClick={() => openSettings('about')}>查看详情</button>
        <button disabled={diagnosticBusy} onClick={() => void copyDiagnostics()}><Copy size={13}/>{diagnosticBusy ? '正在生成…' : '复制诊断'}</button>
        <button className="event-failure-close" aria-label="关闭演出错误提示" title="关闭提示，诊断记录仍会保留" onClick={() => setEventFailure(undefined)}><X size={15}/></button>
      </div>}
    </footer>
    {newEvent && <NewEventDialog assets={snapshot.assets} names={snapshot.drafts.map(record => record.spec.name)} onCreate={createEvent} onClose={() => setNewEvent(false)} onImport={() => { setNewEvent(false); void transferEvent() }} copyDiagnostics={() => void copyDiagnostics()}/>}
    {snapshot.music?.invitation&&page!=='chat'&&!showTasks&&!mediaPreview&&!blockingSurface&&<div className="music-global-prompt"><MusicPrompt state={snapshot.music} pending={pending} request={request}/></div>}
    {notice && <div role={notice.diagnostic ? 'alert' : 'status'} className={`toast ${notice.diagnostic ? 'diagnostic' : ''}`}><span>{notice.message}{notice.diagnostic && <small>需要帮助时，点「复制诊断」把内容发给客服。</small>}</span>{notice.diagnostic && <button className="text-button" onClick={() => void copyDiagnostics()}><Copy size={14}/>复制诊断</button>}{notice.go && <button className="text-button" onClick={() => { const go = notice.go!; setNotice(undefined); goPage(go.page) }}>{notice.go.label}</button>}<button className="icon-button" aria-label="关闭提示" onClick={() => setNotice(undefined)}><X size={16}/></button></div>}
    {snapshot.generationAttention && <GenerationAttentionNotice key={`${snapshot.generationAttention.jobId}:${snapshot.generationAttention.detectedAt}`} attention={snapshot.generationAttention} projectName={snapshot.generationProjects.find(record => record.project.id === snapshot.generationJobs.find(job => job.id === snapshot.generationAttention!.jobId)?.projectId)?.project.name || '视频生成'} request={request} copyDiagnostics={copyDiagnostics}/>}
    {showTasks && <TaskCenter initialJobId={taskFocus} snapshot={snapshot} request={request} onClose={() => setShowTasks(false)} onPreview={asset => {setShowTasks(false);setMediaPreview(asset)}} onEdit={asset => {setShowTasks(false);editAsset(asset)}} onCanvas={() => {setShowTasks(false);goPage('generation')}}/>}
    {mediaPreview && <MediaViewer asset={mediaPreview} assets={snapshot.assets} versions={snapshot.generationJobs.filter(job => { const owner=snapshot.generationJobs.find(item=>item.outputAssetId===mediaPreview.id); return owner && job.projectId===owner.projectId && job.nodeId===owner.nodeId && job.state==='succeeded' }).sort((a,b)=>b.createdAt.localeCompare(a.createdAt))} request={request} onClose={()=>setMediaPreview(undefined)} onEdit={editAsset} onWallpaper={async asset=>{await request({type:'desktop.play',mode:page==='tuling'?'tuling':'wallpaper',item:{kind:'asset',id:asset.id},autoPlay:false},'已设为桌面');setMediaPreview(undefined)}} onTuling={async asset=>{await addToTuling([asset]);setMediaPreview(undefined)}} onTeach={asset=>{setMediaPreview(undefined);setTeach(asset)}}/>}
    {pickFor==='tuling'&&<AssetPicker title="添加到当前装扮" confirm="加入当前装扮" multiple assets={snapshot.assets} exclude={new Set(snapshot.desktop.characterAssetIds)} onClose={()=>setPickFor(undefined)} onPick={async picked=>{await addToTuling(picked.map(c=>c.asset));setPickFor(undefined)}}/>}
    <GuidedTours/>{/* R042：每页第一次打开时的导览（独立一层，见 guided-tour.tsx / tour-steps.ts） */}
    {teach&&<TeachActionDialog asset={teach} onClose={()=>setTeach(undefined)} onDone={label=>{setTeach(undefined);setNotice({message:`图零零学会了“${label}”，聊天时说“${label}”TA 就会演给你看。`,diagnostic:false,go:{label:'去聊天',page:'chat'}})}}/>}


  </div>
}

