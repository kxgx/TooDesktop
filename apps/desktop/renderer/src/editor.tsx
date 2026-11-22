import { regionBounds } from '../../../../packages/events/coordinates.ts'
import { viewRegion } from '../../../../packages/events/region-editing.ts'
import { ForceFieldGuide } from './force-field-controls.tsx'
import { MouseRecorder } from './mouse-recorder.tsx'
import { SequenceVideo, type SequenceVideoHandle } from './sequence-video.tsx'
import { VideoInspector } from './video-inspector.tsx'
import { videoClips, videoIssues, videoFrameAt, videoAt } from '../../../../packages/events/video.ts'
import { changeVideoClip,deleteVideoClip,insertVideoClip,reorderVideoClip,splitVideoClip,replaceVideoClip,linkAction,linkNewAction,videoEditing,fitContent,commitVideoEdit } from '../../../../packages/events/video-editing.ts'
import type { VideoClip } from '../../../../packages/contracts/index.ts'
import { MouseTarget } from './mouse-target.tsx'
import { createMouseTool, mouseTools } from '../../../../packages/events/mouse-editing.ts'
import { MouseLayer, type MouseLayerHandle } from './mouse-layer.tsx'
import { retimeMouse, hitSceneIcon } from '../../../../packages/events/mouse.ts'
import { mouseSequenceIssues } from '../../../../packages/contracts/mouse.ts'
import { EditorLibrary } from './editor-library.tsx'
import { EditorInspector } from './editor-inspector.tsx'
import { EditorTimeline } from './editor-timeline.tsx'
import { useEditorLayout } from './editor-layout.ts'
import { actionCandidates, normalizeTimeline, placeAction } from '../../../../packages/events/timeline.ts'
import { windowPreview } from '../../../../packages/events/window-preview.ts'
import type { WindowAction } from '../../../../packages/contracts/index.ts'
import { WorkspaceHeader } from './ui/workspace-header.tsx'
import { Select } from './ui/select.tsx'
import { useEffect, useMemo, useRef, useState, type PointerEvent } from 'react'
import { ArrowLeft, ArrowUpRight, Check, Eye, Film, Maximize, Monitor, MousePointer2, MoveDown, Pause, Play, Plus, Redo2, RotateCcw, Scan, SkipBack, Undo2, X, FolderOpen } from 'lucide-react'
import type { Asset, Command, DesktopAction, DesktopLayout, EventDraft, IconMotion, PublishedEvent } from '../../../../packages/contracts/index.ts'
import { actionSpan, createIconScenePlayer, motionPresetName, motionPresets, sortedActions } from '../../../../packages/events/animation.ts'
import { fitNewAction, sequenceIssues, starterActions } from '../../../../packages/events/editing.ts'
import { initialRegion } from '../../../../packages/events/region-editing.ts'
import { RegionSelection } from './region-selection.tsx'
import { IconLayer, type IconLayerHandle } from './icon-layer.tsx'
import { useDraftSave } from './use-draft.ts'

const seconds = (ms: number) => (ms / 1000).toFixed(2)
const timecode = (ms: number) => `00:${seconds(ms).padStart(5, '0')}`
const motionPresetOrder = ['legacy', 'drop', 'explode', 'shockwave', 'wind', 'float'] as const
type Props = { initial: EventDraft; assets: Asset[]; request(c: Command, message?: string): Promise<unknown>; onChange(d: EventDraft): void; pending: boolean; onImport(): void; onBack(): void; onNavigationGuard?(guard?: () => Promise<boolean>): void }
const emptyDesktop: DesktopLayout = { bounds: { x: 0, y: 0, width: 2560, height: 1440 }, primary: { x: 0, y: 0, width: 2560, height: 1440 }, displays: [], iconsVisible: true, icons: [] }
const noActions: DesktopAction[] = []

export function Editor({ initial, assets, request, onChange, pending, onImport, onBack, onNavigationGuard }: Props) {
  const [spec, setSpec] = useState(() => normalizeTimeline(initial)), [cursor, setCursor] = useState(0), [playing, setPlaying] = useState(false)
  const [recording, setRecording] = useState<{ atMs: number; endMs: number; replaceId?: string }>()
  const [mousePick, setMousePick] = useState<number>()
  const mouseLayer = useRef<MouseLayerHandle>(null)
  const [mediaError, setMediaError] = useState(''), [mediaWaiting,setMediaWaiting]=useState(false)
  const [selectedVideoId, selectVideo] = useState<string>()
  const [selectedId, select] = useState<string | undefined>(initial.actions.find(a => a.kind === 'icons-fall')?.id), [published, setPublished] = useState<PublishedEvent>(), [message, setMessage] = useState('')
  const [desktop, setDesktop] = useState<DesktopLayout>(), [layoutError, setLayoutError] = useState(''), [loading, setLoading] = useState(false)
  const [drawRegion, setDrawRegion] = useState(false), [preview, setPreview] = useState(true), [referenceTime, setReferenceTime] = useState<number>()
  const [showFields,setShowFields]=useState(false)
  const [rangeEditing, setRangeEditing] = useState(false), previewStop = useRef<number | undefined>(undefined)
  const { timelineSize, setTimelineSize, panelDrag, max: timelineMax } = useEditorLayout()
  const [library, setLibrary] = useState<'actions' | 'media' | 'list'>('actions'), [stageView, setStageView] = useState<'primary' | 'all'>('primary')
  const [, historyChanged] = useState(0), past = useRef<EventDraft[]>([]), future = useRef<EventDraft[]>([])
  const latest = useRef(spec), video = useRef<SequenceVideoHandle>(null), previewIcons = useRef<IconLayerHandle>(null), pendingMediaTime = useRef(0)
  const [fieldDrawPreview,setFieldDrawPreview]=useState<{x:number;y:number;width:number;height:number}>()
  const fieldDraw=useRef<NonNullable<typeof field>['region']|undefined>(undefined)
  const regionStart = useRef<{ x: number; y: number } | undefined>(undefined)
  const saving = useDraftSave(spec)
  const asset = assets.find(a => a.id === spec.assetId), selected = spec.actions.find(a => a.id === selectedId), fall = selected?.kind === 'icons-fall' ? selected : undefined
  const field = selected?.kind === 'force-field' ? selected : undefined, regionAction = fall || field
  const clips = videoClips(spec), selectedVideo = clips.find(c=>c.id===selectedVideoId)
  const layout = desktop || emptyDesktop, scenePlayer = useMemo(() => createIconScenePlayer(preview ? spec.actions : noActions, layout), [preview, spec.actions, layout]), scene = scenePlayer.evaluate(cursor)
  const totalSpan = selected ? actionSpan(selected, desktop) : 0, issues = [...videoIssues(spec,assets),...sequenceIssues(spec, desktop)]
  const hasReveal = spec.actions.some(a => a.kind === 'show-desktop')
  const sorted = sortedActions(spec.actions)
  const affectedIcons = useMemo(() => fall && desktop ? actionCandidates(spec.actions, fall, desktop) : [], [fall, desktop, spec.actions]), fallCount = affectedIcons.length
  const selectedTrack = spec.tracks?.find(track => track.id === selected?.trackId), locked = Boolean(selectedTrack?.locked)
  const windowAction = selected?.kind.startsWith('window-') ? selected as WindowAction : undefined
  const mouseAction = selected?.kind === 'mouse-sequence' ? selected : undefined
  const windowScene = windowPreview(preview ? spec.actions : [], cursor)
  const workArea = layout.displays.find(display => display.primary)?.workArea || layout.primary
  const windowRect = windowScene.bounds
  const windowVisible = windowScene.visible
  const editingRange = Boolean(regionAction && rangeEditing && !playing && !locked)


  function reportMediaError(error: unknown) { const message = '预览视频：' + String(error); setMediaError(message); console.error(message) }
  function remember() { past.current.push(structuredClone(latest.current)); if (past.current.length > 100) past.current.shift(); future.current = []; historyChanged(n => n + 1) }
  function apply(next: EventDraft) { setMediaError('');if(!videoClips(next).length)setMediaWaiting(false);pendingMediaTime.current=Math.min(video.current?video.current.currentTime*1000:pendingMediaTime.current,next.durationMs);setCursor(pendingMediaTime.current); latest.current = next; setSpec(next); onChange(next); setPublished(undefined); setMessage('') }
  function editError(error:unknown){const text=error instanceof Error?error.message:String(error);setMessage(text);console.error('时间线编辑：'+text)}
  function update(patch: Partial<EventDraft>, record = true) { try{let next={ ...latest.current, ...patch };if(patch.actions){next.actionLinks=next.actionLinks?.filter(l=>next.actions.some(a=>a.id===l.actionId)).map(l=>{const a=next.actions.find(a=>a.id===l.actionId)!,old=latest.current.actions.find(a=>a.id===l.actionId),clip=videoClips(next).find(c=>c.id===l.clipId);if(old&&old.atMs!==a.atMs&&clip){if(a.atMs<clip.atMs||a.atMs>=clip.atMs+clip.durationMs)throw Error('动作移出了关联视频，请先将时间关联改为整场时间');return {...l,sourceMs:clip.inMs+a.atMs-clip.atMs}}return l});if(next.videoEditing)next=fitContent(next,desktop)}if(record)remember();apply(next)}catch(error){editError(error)} }
  useEffect(()=>{setCursor(pendingMediaTime.current);if(video.current)video.current.currentTime=pendingMediaTime.current/1000},[spec])
  function actionUpdate(id: string, patch: Record<string, unknown>, record = true) {
    if (latest.current.tracks?.some(t => t.id === latest.current.actions.find(a => a.id === id)?.trackId && t.locked)) return
    const original = latest.current.actions.find(a => a.id === id)
    if (original?.kind === 'mouse-sequence' && typeof patch.durationMs === 'number') patch = { ...patch, ...retimeMouse(original, patch.durationMs) }
    const actions = latest.current.actions.map(a => a.id === id ? { ...a, ...patch } as DesktopAction : a)
    const errors = mouseSequenceIssues(actions, latest.current.durationMs)
    if (errors.length) { setMessage(errors[0]); return }
    update({ actions }, record)
  }
  function undo(redo = false) { pause(); const source = redo ? future : past, target = redo ? past : future, next = source.current.pop(); if (!next) return; target.current.push(structuredClone(latest.current)); apply(next); historyChanged(n => n + 1) }
  function syncVideo(next: number, _fast = false) {
    const element = video.current
    if (!element) return
    const seconds = Math.max(0, Math.min(next / 1000, Number.isFinite(element.duration) ? element.duration : next / 1000))
    if (Math.abs(element.currentTime - seconds) < .008) return
    element.currentTime = seconds
  }
  function seek(ms: number, fast = false) {
    const next = Math.max(0, Math.min(latest.current.durationMs, ms))
    pendingMediaTime.current = next; setCursor(next); previewIcons.current?.update(next); mouseLayer.current?.update(next); syncVideo(next, fast)
  }
  function pause() { video.current?.pause(); setPlaying(false) }
  function play() { if (!video.current) return; if (playing) pause(); else { previewStop.current = undefined; setReferenceTime(undefined); setDrawRegion(false); if (cursor >= spec.durationMs - 50) seek(0); void video.current.play().catch(error => reportMediaError(error)) } }
  function previewAction() { if (!selected || !video.current) return; setDrawRegion(false); setReferenceTime(undefined); setPreview(true); previewStop.current = selected.kind === 'icons-fall' && selected.motion.preset !== 'legacy' ? spec.durationMs : Math.min(spec.durationMs, selected.atMs + Math.max(700, totalSpan) + 200); seek(Math.max(0, selected.atMs - 300)); void video.current.play().catch(reportMediaError) }
  function choose(id?: string, jump = false) { selectVideo(undefined); select(id); setMousePick(undefined); setDrawRegion(false); if (jump) { pause(); const a = latest.current.actions.find(a => a.id === id); if (a) seek(a.atMs) } }
  function chooseVideo(id?:string){choose();selectVideo(id)}
  function addVideoAsset(id:string,at?:number){const asset=assets.find(a=>a.id===id);if(!asset)return;pause();try{const next=insertVideoClip(latest.current,asset,at,assets,desktop);update(next.spec);chooseVideo(next.clip.id);if(next.clip.durationMs<(asset.durationMs||0))setMessage('已按当前位置的空隙裁短新片段；开启自动衔接可插入完整视频。')}catch(error){editError(error)}}
  function changeVideo(id:string,patch:Partial<VideoClip>){pause();try{update(changeVideoClip(latest.current,id,patch,assets,desktop))}catch(error){editError(error)}}
  function deleteVideo(leaveGap=false){if(!selectedVideoId)return;pause();try{const next=deleteVideoClip(latest.current,selectedVideoId,leaveGap,assets,desktop);update(next.spec);chooseVideo(next.selectedId);seek(next.seekMs)}catch(error){editError(error)}}
  function reorderVideo(direction:number){if(!selectedVideoId)return;pause();try{const index=videoClips(latest.current).findIndex(c=>c.id===selectedVideoId);if(index+direction<0||index+direction>=clips.length)return;update(reorderVideoClip(latest.current,selectedVideoId,index+direction,assets,desktop))}catch(error){editError(error)}}
  function splitVideo(){if(!selectedVideoId)return;pause();try{const next=splitVideoClip(latest.current,selectedVideoId,cursor,assets,desktop);update(next.spec);chooseVideo(next.clip.id)}catch(error){editError(error)}}
  function replaceVideo(id:string){if(!selectedVideoId)return;const asset=assets.find(a=>a.id===id);if(!asset)return;pause();try{update(replaceVideoClip(latest.current,selectedVideoId,asset,assets,desktop))}catch(error){editError(error)}}
  function associateAction(id:string,clipId?:string){pause();try{update(commitVideoEdit(latest.current,linkAction(latest.current,id,clipId),assets,desktop))}catch(error){editError(error)}}
  function changeVideoSettings(patch:Partial<NonNullable<EventDraft['videoEditing']>>){pause();try{update(fitContent({...latest.current,videoClips:videoClips(latest.current),videoEditing:{...videoEditing(latest.current),...patch}},desktop))}catch(error){editError(error)}}
  function editRange() { pause(); setRangeEditing(true); setDrawRegion(false) }
  function add(kind: DesktopAction['kind'], at = cursor, preset?: string, track?: string) {
    if (latest.current.actions.length >= 64) return
    let action: DesktopAction
    try { action = fitNewAction(kind, at, spec.durationMs, desktop) } catch (error) { setMessage(String(error)); return }
    if (action.kind === 'mouse-sequence') {
      if (!desktop) { setMessage('请先刷新桌面，再放置鼠标动作。'); return }
      const tool = mouseTools.find(t => t.id === preset) || mouseTools[0]
      const nextClip = latest.current.actions.filter(a => a.kind === 'mouse-sequence' && a.atMs > at).sort((a, b) => a.atMs - b.atMs)[0]
      try { action = createMouseTool(tool.id, Math.round(at), Math.min(spec.durationMs, nextClip?.atMs ?? spec.durationMs) - Math.round(at), desktop) } catch (error) { setMessage(String(error)); return }
      const errors = mouseSequenceIssues([...latest.current.actions, action], spec.durationMs)
      if (errors.length) { setMessage(errors[0]); return }
    }
    if ((action.kind === 'icons-fall' || action.kind === 'force-field') && desktop) {
      const r = initialRegion(desktop, stageView === 'primary' ? desktop.primary : desktop.bounds)
      if (stageView === 'primary') { const p = viewRegion(desktop.bounds, desktop.primary); action.coordinateSpace = 'primary'; action.region = { x:(r.x-p.x)/p.width, y:(r.y-p.y)/p.height, width:r.width/p.width, height:r.height/p.height } }
      else { action.coordinateSpace = 'desktop'; action.region = r }
    }
    if (action.kind === 'force-field' && ['directional','attract','repel'].includes(preset||'')) action.forceType=preset as typeof action.forceType
    if (action.kind === 'icons-fall' && preset && [...motionPresetOrder, 'custom'].includes(preset as typeof motionPresetOrder[number])) {
      action.motion = structuredClone(motionPresets[preset === 'custom' ? 'drop' : preset as typeof motionPresetOrder[number]].motion)
      if (preset === 'custom') action.motion.preset = 'custom'
      action.style = preset === 'explode' ? 'tumble' : preset === 'float' ? 'float' : 'gravity'
      if (preset === 'explode') { action.order = 'center-out'; action.staggerMs = 0 }
    }
    update(linkNewAction(placeAction(latest.current, action, desktop, track, track === '__new__'),action.id)); choose(action.id); pause(); setRangeEditing(true)
    if ('durationMs' in action && action.durationMs < (kind === 'window-move' ? 1000 : 900)) setMessage('已保留插入位置，并缩短时间窗以适应片尾。')
  }
  function recordMouse(replaceId?: string) {
    pause(); setDrawRegion(false); setRangeEditing(false); setPreview(true)
    if (!desktop || !asset) { setMessage('请先选择视频并刷新桌面。'); return }
    if (!replaceId && latest.current.actions.length >= 64) { setMessage('动作已满，请先删除一个动作。'); return }
    const old = latest.current.actions.find(a => a.id === replaceId)
    if (old && latest.current.tracks?.some(t => t.id === old.trackId && t.locked)) return
    const atMs = Math.round(old?.atMs ?? cursor), others = latest.current.actions.filter(a => a.kind === 'mouse-sequence' && a.id !== replaceId)
    if (others.some(a => a.kind === 'mouse-sequence' && atMs >= a.atMs && atMs < a.atMs + a.durationMs)) { setMessage('此处已有鼠标操作，请移动播放头，或选中片段后重新录制。'); return }
    const endMs = Math.min(latest.current.durationMs, ...others.filter(a => a.atMs > atMs).map(a => a.atMs))
    if (endMs - atMs < 200) { setMessage('此处没有足够时间，请把播放头向前移动。'); return }
    previewStop.current = undefined; seek(atMs); setRecording({ atMs, endMs, replaceId })
  }
  function recordBlocked(point: {x:number;y:number}, ms: number, drag: boolean) {
    const x = point.x * layout.bounds.width, y = point.y * layout.bounds.height, gx = x + layout.bounds.x, gy = y + layout.bounds.y
    if (!layout.displays.some(d => gx >= d.workArea.x && gx < d.workArea.x + d.workArea.width && gy >= d.workArea.y && gy < d.workArea.y + d.workArea.height)) return '录制目标需要在桌面工作区内'
    const win = windowPreview(spec.actions, ms), r = win.bounds
    if (win.visible && gx >= workArea.x + r.x * workArea.width && gx <= workArea.x + (r.x + r.width) * workArea.width && gy >= workArea.y + r.y * workArea.height && gy <= workArea.y + (r.y + r.height) * workArea.height) return '这里是此电脑窗口，请使用窗口动作编排'
    if (drag) { const current = scenePlayer.evaluate(ms); if (hitSceneIcon(point, layout, current.icons)) return '拖动必须从桌面空白处开始，起点不能覆盖图标' }
  }
  function useStarter() { if(spec.tracks?.some(t=>t.locked)){setMessage('请先解锁轨道，再替换示例编排。');return} pause(); const actions = starterActions(spec.durationMs, desktop); update(normalizeTimeline({ ...latest.current, tracks: [], actions }, desktop)); choose(actions.find(a => a.kind === 'icons-fall')!.id); seek(0) }
  function deleteAction() { if (locked) return; update({ actions: latest.current.actions.filter(a => a.id !== selectedId) }); choose() }
  function duplicateAction() {
    if (!selected || locked || spec.actions.length >= 64) return
    const clone = { ...structuredClone(selected), id: crypto.randomUUID() }
    if (clone.kind === 'mouse-sequence') {
      clone.atMs += clone.durationMs
      for (const a of sorted.filter(a => a.kind === 'mouse-sequence')) if (a.kind === 'mouse-sequence' && a.atMs + a.durationMs > clone.atMs && a.atMs < clone.atMs + clone.durationMs) clone.atMs = a.atMs + a.durationMs
      const errors = mouseSequenceIssues([...spec.actions, clone], spec.durationMs)
      if (errors.length) { setMessage('后方没有足够空闲时间复制这段鼠标操作。'); return }
    }
    update(linkNewAction(placeAction(spec, clone, desktop),clone.id)); choose(clone.id)
  }
  async function refresh() { setLoading(true); setLayoutError(''); try { const reply = await window.too.request({ type: 'desktop.layout' }); if (!reply.ok) throw new Error(reply.error); setDesktop(reply.data as DesktopLayout) } catch (error) { setLayoutError(String(error)) } finally { setLoading(false) } }
  useEffect(() => { void refresh() }, [])
  useEffect(() => {
    if (!playing) return
    let frame = 0, lastUiUpdate = 0
    const tick = (now: number) => { const v = video.current; if (v) { const ms = v.currentTime * 1000, next = Math.min(ms, latest.current.durationMs); previewIcons.current?.update(next); mouseLayer.current?.update(next); if (now - lastUiUpdate >= 50) { lastUiUpdate = now; setCursor(next) }; if (ms >= (previewStop.current ?? latest.current.durationMs)) { const end = previewStop.current ?? latest.current.durationMs; v.pause(); setPlaying(false); v.currentTime = end / 1000; setCursor(end); previewStop.current = undefined } }; frame = requestAnimationFrame(tick) }
    frame = requestAnimationFrame(tick); return () => cancelAnimationFrame(frame)
  }, [playing])
  async function save(publish = false) {
    pause()
    try {
      await saving.flush()
      if (publish) {
        const publishing = structuredClone(latest.current)
        const result = await request({ type: 'event.publish', spec: publishing }) as PublishedEvent
        if (JSON.stringify(latest.current) === JSON.stringify(publishing)) { setPublished(result); setMessage('') }
        else setMessage(`v${result.revision} 已发布；之后的修改已留在草稿中。`)
      } else setMessage('草稿已保存，可随时回来继续编辑。')
    } catch (error) { setMessage(String(error)) }
  }
  async function leave(callback: () => void) { pause(); try { await saving.flush(); callback() } catch {} }
  useEffect(() => {
    onNavigationGuard?.(async () => {
      if (recording) { setMessage('请先完成或取消鼠标录制，再切换作品。'); return false }
      pause()
      try { await saving.flush(); return true } catch { return false }
    })
    return () => onNavigationGuard?.()
  })
  async function perform() { if (!published) return; try { await request({ type: 'event.trigger', revisionId: published.revisionId, revealDesktop: false }) } catch {} }
  function stagePoint(e: PointerEvent<HTMLDivElement>) { const b = regionAction ? regionBounds(regionAction, layout) : layout.bounds; const rect = e.currentTarget.getBoundingClientRect(); return { x: Math.max(0, Math.min(1, (view.x - b.x + (e.clientX - rect.left) / rect.width * view.width) / b.width)), y: Math.max(0, Math.min(1, (view.y - b.y + (e.clientY - rect.top) / rect.height * view.height) / b.height)) } }
  function beginRegion() { editRange(); setDrawRegion(!drawRegion); setPreview(true) }
  function applyMotionPreset(preset: typeof motionPresetOrder[number]) {
    if (!fall) return
    const style = preset === 'explode' ? 'tumble' : preset === 'shockwave' ? 'bounce' : preset === 'wind' || preset === 'float' ? 'float' : preset === 'legacy' ? fall.style : 'gravity'
    const staggerMs = preset === 'explode' ? 0 : preset === 'shockwave' ? 25 : preset === 'wind' || preset === 'float' ? 40 : fall.staggerMs
    const order = preset === 'explode' || preset === 'shockwave' || preset === 'float' ? 'center-out' : fall.order
    actionUpdate(fall.id, { motion: structuredClone(motionPresets[preset].motion), style, staggerMs, order })
  }
  function updateMotion(patch: Partial<IconMotion>, record = true) {
    if (!fall) return
    actionUpdate(fall.id, { motion: { ...fall.motion, ...patch, preset: 'custom' } }, record)
  }
  const { bounds: b, primary: p } = layout, view = stageView === 'primary' ? p : b
  const videoPlacement = { left: `${(p.x - view.x) / view.width * 100}%`, top: `${(p.y - view.y) / view.height * 100}%`, width: `${p.width / view.width * 100}%`, height: `${p.height / view.height * 100}%` }
  const iconPlacement = { left: `${(b.x - view.x) / view.width * 100}%`, top: `${(b.y - view.y) / view.height * 100}%`, width: `${b.width / view.width * 100}%`, height: `${b.height / view.height * 100}%` }
  const starterCard = <div className="starter-card"><span>快速开始</span><strong>图标依次落下，再回到原位</strong><p>自动安排显示桌面、掉落和恢复。</p><button disabled={!desktop || !asset} onClick={useStarter}><MoveDown size={14}/>{spec.actions.length > 1 ? '替换为示例编排' : '应用示例编排'}</button>{spec.actions.length > 1 && <small>替换当前动作，可用撤销恢复。</small>}</div>
  return <div className={'sequence-editor' + (recording ? ' is-mouse-recording' : '')} tabIndex={-1} onKeyDown={e => {
    if (recording) return
    if ((e.target as HTMLElement).matches('input,select,textarea')) return
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); undo(e.shiftKey) }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); void save() }
    if (e.key === 'Delete' && selected) { e.preventDefault(); deleteAction() }
    if (e.key === 'Delete' && selectedVideo) { e.preventDefault(); deleteVideo() }
    if (e.code === 'Space') { e.preventDefault(); play() }
    if (e.key === 'Escape') {fieldDraw.current=undefined;setFieldDrawPreview(undefined);regionStart.current=undefined;setDrawRegion(false)}
  }}>
    <WorkspaceHeader title={<><div className="editor-project"><input disabled={!!recording} aria-label="演出名称" value={spec.name} maxLength={120} onFocus={remember} onChange={e => update({name:e.target.value}, false)}/></div><button disabled={!!recording} aria-label="保存草稿" className={`autosave ${saving.error ? 'error' : ''}`} title={saving.error || '保存草稿 · Ctrl+S'} onClick={() => void save()}><Check size={12}/>{saving.status}</button></>} actions={<><button className="text-button" disabled={!!recording} aria-label="返回演出库" title="返回演出库" onClick={() => void leave(onBack)}><ArrowLeft size={14}/>作品库</button><button className="icon-button" aria-label="撤销" title="撤销 Ctrl+Z" disabled={!!recording || !past.current.length} onClick={() => undo()}><Undo2 size={14}/></button><button className="icon-button" aria-label="重做" title="重做 Ctrl+Shift+Z" disabled={!!recording || !future.current.length} onClick={() => undo(true)}><Redo2 size={14}/></button><button aria-label="发布演出" className="primary" disabled={!!recording || pending || !asset || !spec.name.trim() || issues.length > 0} onClick={() => void save(true)}><ArrowUpRight size={14}/>发布</button></>}/>

    {published && <div className="publish-result"><Check size={17}/><span>v{published.revision} 已发布，可以在桌面播放这版演出。</span><button disabled={pending} onClick={() => void perform()}><Play size={14}/>播放演出</button><button className="icon-button" aria-label="关闭发布提示" onClick={() => setPublished(undefined)}><X size={14}/></button></div>}
    <div className="sequence-workspace">
      <EditorLibrary onAddVideo={addVideoAsset} onRecord={() => recordMouse()} spec={spec} assets={assets} desktop={desktop} asset={asset} cursor={cursor} selectedId={selectedId} library={library} setLibrary={setLibrary} onImport={onImport} pause={pause} seek={seek} update={update} choose={choose} add={add} starterCard={starterCard}/>
      <section className="sequence-preview"><div className="preview-heading"><strong title="仅预览，不操作真实桌面">演出预览</strong><div><label className="preview-effects-toggle" title="显示当前时刻的全部力场辅助线"><input aria-label="显示全部力场" type="checkbox" checked={showFields} onChange={e=>setShowFields(e.target.checked)}/><Scan size={13}/></label><label className="preview-effects-toggle" title="显示动作效果"><input aria-label="显示动作效果" type="checkbox" checked={preview} onChange={e => setPreview(e.target.checked)}/><Eye size={13}/></label><Select aria-label="预览范围" value={stageView} onChange={e => setStageView(e.target.value as 'primary' | 'all')}><option value="primary">主屏幕</option><option value="all">全部屏幕</option></Select></div></div>
        <div className="range-context">{recording ? <div className="mouse-record-controls"/> : <><button className={'mouse-record-button ' + (recording ? 'recording' : '')} aria-label={recording ? '完成鼠标录制' : '录制鼠标'} disabled={!desktop || !asset} onClick={() => recording ? window.dispatchEvent(new Event('too-mouse-record-stop')) : recordMouse()}><MousePointer2 size={14}/>{recording ? '完成录制' : '录制鼠标'}</button><span id="region-help" className="sr-only">拖动范围框选择目标；调整参数和选择动作不会改变播放头。</span><div className="stage-tools"><button aria-label="查看效果" aria-pressed={!rangeEditing} className={!rangeEditing ? 'selected' : ''} onClick={() => {setRangeEditing(false);setDrawRegion(false)}}><MousePointer2 size={14}/>查看</button><button aria-label="调整范围" title="编辑目标 · 保持当前播放位置" disabled={locked || !(regionAction || mouseAction || windowAction && ['window-open','window-move'].includes(windowAction.kind))} className={rangeEditing ? 'selected' : ''} onClick={editRange}><Scan size={14}/>编辑目标</button></div><button aria-label={field?"重新绘制力场范围":"重新框选图标"} title={field?"重新绘制力场范围":"重新框选图标"} disabled={!regionAction || locked} onClick={beginRegion}><Plus size={14}/></button><button aria-label={field?"力场覆盖整个桌面":"选择全部图标"} title="选择整个桌面区域" disabled={!regionAction || locked} onClick={() => { if(regionAction) {editRange(); actionUpdate(regionAction.id, {region:{x:0,y:0,width:1,height:1}})} }}><Maximize size={14}/></button></>}</div>
        <div className="stage-container"><div className={`sequence-stage ${editingRange ? 'range-editing' : ''} ${drawRegion && regionAction ? 'drawing-region' : ''}`} style={{ aspectRatio: `${view.width}/${view.height}`, width: `min(100cqw, ${view.width / view.height * 100}cqh)` }} onPointerDown={e => { if (!regionAction || !drawRegion) return; e.preventDefault(); e.currentTarget.setPointerCapture(e.pointerId); if(!field)remember(); fieldDraw.current=undefined; regionStart.current = stagePoint(e) }} onPointerMove={e => {
          if (!regionAction || !regionStart.current || !e.currentTarget.hasPointerCapture(e.pointerId)) return
          const point = stagePoint(e), start = regionStart.current, x = Math.min(.999, start.x, point.x), y = Math.min(.999, start.y, point.y)
          const region={x,y,width:Math.min(1-x,Math.max(.001,Math.abs(start.x-point.x))),height:Math.min(1-y,Math.max(.001,Math.abs(start.y-point.y)))}
          if(field){fieldDraw.current=region;setFieldDrawPreview(region)}else actionUpdate(regionAction.id,{region},false)
        }} onPointerUp={e => { if(field&&fieldDraw.current){remember();actionUpdate(field.id,{region:fieldDraw.current},false)}fieldDraw.current=undefined;setFieldDrawPreview(undefined);if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId); regionStart.current = undefined; setDrawRegion(false) }} onPointerCancel={() => { fieldDraw.current=undefined;setFieldDrawPreview(undefined);regionStart.current = undefined; setDrawRegion(false) }}>
          <div className="screen-outline" style={videoPlacement}/>{clips.length ? <SequenceVideo onWaiting={setMediaWaiting} ref={video} spec={spec} assets={assets} style={{ ...videoPlacement, objectFit: spec.fit }} onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => { setPlaying(false); seek(latest.current.durationMs) }} onError={reportMediaError}/> : <div className="no-preview"><Film size={30}/><p>时间线暂无视频</p><button onClick={() => setLibrary('media')}>从素材库选择</button></div>}
          {desktop && <div className="preview-icon-viewport" style={iconPlacement}><IconLayer ref={previewIcons} desktop={desktop} actions={preview ? spec.actions : noActions} currentMs={cursor} preview/></div>}
          {windowVisible && <div className="preview-event-window" aria-label="此电脑窗口示意" style={{ left: `${(workArea.x - view.x + windowRect.x * workArea.width) / view.width * 100}%`, top: `${(workArea.y - view.y + windowRect.y * workArea.height) / view.height * 100}%`, width: `${windowRect.width * workArea.width / view.width * 100}%`, height: `${windowRect.height * workArea.height / view.height * 100}%` }}><header><Monitor size={12}/><span>此电脑</span><span>— □ ×</span></header><div><FolderOpen size={20}/><span>此电脑 · 窗口示意</span></div></div>}
          {desktop && !recording && preview && <div className="preview-icon-viewport mouse-viewport" style={iconPlacement}><MouseLayer ref={mouseLayer} desktop={desktop} actions={spec.actions} currentMs={cursor}/></div>}
          {desktop?.taskbars?.map((bar, index) => <img key={index} className="preview-taskbar" alt="当前任务栏快照" title="任务栏快照 · 刷新桌面时更新" draggable={false} src={bar.image} style={{ left: `${(bar.bounds.x - view.x) / view.width * 100}%`, top: `${(bar.bounds.y - view.y) / view.height * 100}%`, width: `${bar.bounds.width / view.width * 100}%`, height: `${bar.bounds.height / view.height * 100}%` }}/>) }
          {showFields && !recording && spec.actions.filter(a=>a.kind==='force-field'&&a.id!==field?.id&&a.atMs<=cursor&&a.atMs+a.durationMs>cursor).map(a=>a.kind==='force-field'&&<ForceFieldGuide key={a.id} action={a} desktop={layout} view={view} editing={false} onStart={()=>{}} onChange={()=>{}}/>)}
          {fieldDrawPreview&&field&&<ForceFieldGuide action={{...field,region:fieldDrawPreview}} desktop={layout} view={view} editing={false} onStart={()=>{}} onChange={()=>{}}/>}
          {field && !recording && !drawRegion && <ForceFieldGuide action={field} desktop={layout} view={view} editing={editingRange} onStart={remember} onChange={patch=>actionUpdate(field.id,patch,false)}/>}
          {windowAction && rangeEditing && !playing && !locked && ['window-open','window-move'].includes(windowAction.kind) && <RegionSelection key={windowAction.id} caption="窗口目标范围" minSize={.2} count={1} region={windowAction.bounds} bounds={workArea} view={view} onStart={remember} onChange={bounds=>{const width=Math.max(.2,bounds.width),height=Math.max(.2,bounds.height);actionUpdate(windowAction.id,{bounds:{...bounds,width,height,x:Math.min(bounds.x,1-width),y:Math.min(bounds.y,1-height)}},false)}}/>}
          {regionAction && editingRange && <RegionSelection key={regionAction.id} deferCommit={!!field} caption={field ? "力场作用范围" : undefined} region={regionAction.region} bounds={regionBounds(regionAction, layout)} view={view} count={fallCount} onStart={remember} onChange={region => actionUpdate(regionAction.id, { region }, false)}/>}
          {fall && editingRange && referenceTime !== undefined && affectedIcons.map((icon, index) => <div className="affected-icon" key={icon.id} style={{ left: `${(icon.x + b.x - view.x) / view.width * 100}%`, top: `${(icon.y + b.y - view.y) / view.height * 100}%`, width: `${icon.width / view.width * 100}%`, height: `${icon.height / view.height * 100}%` }}><span>{index + 1}</span></div>)}
          {mouseAction && desktop && rangeEditing && !playing && !locked && !recording && <MouseTarget key={mouseAction.id} action={mouseAction} desktop={desktop} view={view} pick={mousePick} onPicked={() => setMousePick(undefined)} onChange={points => actionUpdate(mouseAction.id, { points })}/> }
          {recording && desktop && <MouseRecorder key={recording.atMs + ':' + recording.replaceId} {...recording} desktop={desktop} view={view} getTime={() => (video.current?.currentTime ?? recording.atMs / 1000) * 1000} blocked={recordBlocked} onPause={pause} onStart={() => { void video.current?.play().catch(error => { reportMediaError(error); setRecording(undefined) }) }} onFinish={(action, note) => {
            pause(); const take = recording; setRecording(undefined)
            if (action) {
              const original = latest.current.actions.find(a => a.id === take.replaceId)
              if (original) { action.id = original.id; action.trackId = original.trackId }
              const next = { ...latest.current, actions: latest.current.actions.filter(a => a.id !== take.replaceId) }
              const errors = mouseSequenceIssues([...next.actions, action], next.durationMs)
              if (errors.length) { setMessage(errors[0]); return }
              update(original?placeAction(next, action, desktop, action.trackId):linkNewAction(placeAction(next, action, desktop, action.trackId),action.id)); choose(action.id); seek(action.atMs); setMessage('鼠标操作已录入时间线；拖动片段边缘可整体调速。')
            } else { seek(take.atMs); if (note) setMessage(note) }
          }}/>}
        </div></div>
        <div className="sequence-preview-controls"><div className="monitor-transport"><button className="icon-button" aria-label="回到开始" title="回到开始" onClick={() => {pause();seek(0)}}><SkipBack size={15}/></button><button className="preview-play" aria-label={playing ? '暂停预览' : '播放预览'} title="播放全部 / 暂停 · 空格" disabled={!asset} onClick={play}>{playing ? <Pause size={16}/> : <Play size={16}/>}</button><button className="preview-action-button" title="播放所选动作" disabled={!selected || !asset} onClick={previewAction}><Play size={13}/>所选</button></div><label className="preview-time" title="播放位置，单位秒"><input aria-label="播放头位置" type="number" min={0} max={spec.durationMs/1000} step={.01} value={Math.round(cursor/10)/100} onChange={e=>{pause();seek(Number(e.target.value)*1000)}}/><span> / {seconds(spec.durationMs)}s</span></label><button className="icon-button" aria-label="刷新图标" title="刷新桌面图标与任务栏快照" disabled={loading} onClick={() => void refresh()}><RotateCcw size={14}/></button></div>
        <div className={'stage-note ' + (layoutError ? 'error' : '')} role="status">{layoutError || (mediaWaiting ? '正在加载目标画面 · 播放时间已暂停' : clips.length&&!videoAt(spec,cursor) ? videoFrameAt(spec,cursor)?.hold ? '预览：保持上一段末帧 · 动作继续按时间线执行' : '预览：黑场 · 动作继续按时间线执行' : referenceTime !== undefined ? '参考：动作开始前 · ' + timecode(cursor) : fall ? fallCount + ' 个候选图标 · ' + motionPresetName(fall.motion) : scene.desktopShown ? '模拟：桌面已展示' : '仅预览 · 不操作真实桌面')}{selected && <button onClick={()=>{pause(); if(referenceTime === undefined){setReferenceTime(cursor);seek(Math.max(0,selected.atMs-1))}else{seek(referenceTime);setReferenceTime(undefined)}}}>{referenceTime === undefined ? '定位动作前' : '返回原时间'}</button>}</div>
      </section>
      {selectedVideo ? <VideoInspector linkedCount={spec.actionLinks?.filter(l=>l.clipId===selectedVideoId).length||0} autoJoin={videoEditing(spec).autoJoin} assets={assets} onReplace={replaceVideo} onReorder={reorderVideo} clip={selectedVideo} asset={assets.find(a=>a.id===selectedVideo.assetId)} onChange={patch=>changeVideo(selectedVideo.id,patch)} onDelete={deleteVideo} onSplit={splitVideo} onClose={()=>choose()}/> : <EditorInspector assets={assets} onLink={associateAction} onVideoSettings={changeVideoSettings} onRecord={recordMouse} onDuplicate={duplicateAction} onMousePick={index => { editRange(); setMousePick(index) }} spec={spec} selected={selected} fall={fall} windowAction={windowAction} desktop={desktop} asset={asset} locked={locked} fallCount={fallCount} totalSpan={totalSpan} issues={issues} hasReveal={hasReveal} sorted={sorted} cursor={cursor} actionUpdate={actionUpdate} update={update} updateMotion={updateMotion} applyMotionPreset={applyMotionPreset} choose={choose} remember={remember} pause={pause} seek={seek} deleteAction={deleteAction} setLibrary={setLibrary}/>}
    </div>
    <div className="panel-resizer" role="separator" aria-label="调整预览与时间线高度" aria-orientation="horizontal" aria-valuenow={timelineSize} aria-valuemin={200} aria-valuemax={timelineMax} tabIndex={0} onPointerDown={e => { e.currentTarget.setPointerCapture(e.pointerId); panelDrag.current = { y: e.clientY, size: timelineSize } }} onPointerMove={e => { if (panelDrag.current && e.currentTarget.hasPointerCapture(e.pointerId)) setTimelineSize(panelDrag.current.size + panelDrag.current.y - e.clientY) }} onPointerUp={e => { e.currentTarget.releasePointerCapture(e.pointerId); panelDrag.current = undefined }} onKeyDown={e => { if (e.key === 'ArrowUp' || e.key === 'ArrowDown') { e.preventDefault(); setTimelineSize(timelineSize + (e.key === 'ArrowUp' ? 10 : -10)) } }}/>
    <EditorTimeline onAutoJoin={autoJoin=>changeVideoSettings({autoJoin})} assets={assets} selectedVideoId={selectedVideoId} onSelectVideo={chooseVideo} onVideoChange={changeVideo} onAddVideo={addVideoAsset} spec={spec} desktop={desktop} asset={asset} selectedId={selectedId} cursor={cursor} height={timelineSize} onSelect={choose} onSeek={seek} onPause={pause} onChange={actionUpdate} onTracks={tracks=>update({tracks})} onMessage={setMessage} onAdd={add}/>
    {(message || saving.error || mediaError || layoutError) && <div className="sequence-status" role="status"><span>{saving.error || mediaError || layoutError || message}</span>{(message || saving.error || mediaError || layoutError) && <button onClick={()=>void request({type:'app.copy-diagnostics'})}>复制诊断</button>}<button aria-label="关闭编辑提示" onClick={()=>{setMessage('');setMediaError('');setLayoutError('')}}><X size={13}/></button></div>}
  </div>
}
