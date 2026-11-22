import { forceFieldNames } from '../../../../packages/events/force-fields.ts'
import { mouseActionName } from '../../../../packages/events/mouse-editing.ts'
import { videoEditing,videoEnd } from '../../../../packages/events/video-editing.ts'
import { VideoTrack } from './video-track.tsx'
import type { VideoClip } from '../../../../packages/contracts/index.ts'
import { useLayoutEffect, useRef, useState, type PointerEvent } from 'react'
import { Film, LockKeyhole, Magnet, MousePointer2, UnlockKeyhole, ZoomIn } from 'lucide-react'
import type { Asset, DesktopAction, DesktopLayout, EventDraft, EventTrack } from '../../../../packages/contracts/index.ts'
import { actionNames, actionSpan, motionPresetName } from '../../../../packages/events/animation.ts'
import { groupFor, overlaps, snapTime } from '../../../../packages/events/timeline.ts'
import { Select } from './ui/select.tsx'

const seconds = (ms: number) => (ms / 1000).toFixed(2)
type Gesture = { action: DesktopAction; x: number; resize: boolean; patch?: { atMs?: number; durationMs?: number }; moved: boolean }
type Props = {
  onAutoJoin(value:boolean):void;assets:Asset[];selectedVideoId?:string;onSelectVideo(id?:string):void;onVideoChange(id:string,patch:Partial<VideoClip>):void;onAddVideo(id:string,at?:number):void
  spec: EventDraft; desktop?: DesktopLayout; asset?: Asset; selectedId?: string; cursor: number; height: number
  onSelect(id?: string): void; onSeek(ms: number): void; onPause(): void
  onChange(id: string, patch: { atMs?: number; durationMs?: number }): void
  onTracks(tracks: EventTrack[]): void; onMessage(message: string): void
  onAdd(kind: DesktopAction['kind'], at: number, preset?: string, track?: string): void
}
export function EditorTimeline({ onAutoJoin,assets,selectedVideoId,onSelectVideo,onVideoChange,onAddVideo,spec, desktop, asset, selectedId, cursor, height, onSelect, onSeek, onPause, onChange, onTracks, onMessage, onAdd }: Props) {
  const scroll = useRef<HTMLDivElement>(null), lanes = useRef<HTMLDivElement>(null), gesture = useRef<Gesture | undefined>(undefined)
  const [viewport, setViewport] = useState({width:1000,left:0})
  useLayoutEffect(()=>{const el=scroll.current!;const update=()=>setViewport({width:el.clientWidth,left:el.scrollLeft});const observer=new ResizeObserver(update);observer.observe(el);update();return()=>observer.disconnect()},[])
  const [zoom, setZoom] = useState(1), [snapping, setSnapping] = useState(true)
  const [ghost, setGhost] = useState<{ id: string; action: DesktopAction }>(), [guide, setGuide] = useState<number>()
  const baseDuration=useRef(spec.durationMs),viewDuration=useRef(spec.durationMs)
  viewDuration.current=Math.max(viewDuration.current,spec.durationMs)
  const tracks = spec.tracks || [], duration = viewDuration.current
  const rows = tracks
  useLayoutEffect(() => {
    const viewport = scroll.current, clip = lanes.current?.querySelector('.sequence-clip.selected')
    if (!viewport || !clip) return
    const frame = viewport.getBoundingClientRect(), rect = clip.getBoundingClientRect()
    if (rect.bottom > frame.bottom - 8) viewport.scrollTop += rect.bottom - frame.bottom + 8
    else if (rect.top < frame.top + 40) viewport.scrollTop -= frame.top + 40 - rect.top
  }, [selectedId, height, tracks.length])
  const visibleSpan = baseDuration.current / zoom, visibleStart = viewport.left / Math.max(1,viewport.width-148) * visibleSpan
  const rawStep = Math.max(100, visibleSpan / 10), unit = 10 ** Math.floor(Math.log10(rawStep))
  const step = ([1,2,5,10].find(n=>n*unit>=rawStep)||10)*unit
  const firstTick = Math.max(0,Math.floor(visibleStart/step)*step), lastTick = Math.min(duration,visibleStart+visibleSpan+step)
  const ticks = Array.from({ length: Math.max(0,Math.floor((lastTick-firstTick)/step)+1) }, (_, i) => firstTick+i*step)
  const coordinate = (x: number) => { const r = lanes.current!.getBoundingClientRect(); return Math.max(0, Math.min(duration, (x - r.left) / r.width * duration)) }
  const scrub = (e: PointerEvent) => { onPause(); onSeek(Math.round(coordinate(e.clientX))) }
  const cancel = () => { gesture.current = undefined; setGhost(undefined); setGuide(undefined) }
  function move(e: PointerEvent<HTMLButtonElement>) {
    const g = gesture.current
    if (!g || !e.currentTarget.hasPointerCapture(e.pointerId) || Math.abs(e.clientX - g.x) < 3) return
    onPause(); g.moved = true
    const a = g.action, width = lanes.current!.getBoundingClientRect().width
    const dt = (e.clientX - g.x) / width * duration, span = actionSpan(a, desktop)
    let desired = g.resize ? a.atMs + span + dt : a.atMs + dt
    const targets = [0, duration, cursor, ...spec.actions.filter(other => other.id !== a.id).flatMap(other => [other.atMs, other.atMs + actionSpan(other, desktop)])]
    const start = snapTime(desired, targets, 8 / width * duration)
    const end = g.resize ? start : snapTime(desired + span, targets, 8 / width * duration)
    let target: number | undefined
    if (snapping && !e.altKey) {
      if (start.target !== undefined && (end.target === undefined || Math.abs(start.value - desired) <= Math.abs(end.value - desired - span))) { desired = start.value; target = start.target }
      else if (end.target !== undefined) { desired = end.value - span; target = end.target }
    }
    const originalDuration = 'durationMs' in a ? a.durationMs : 0
    g.patch = g.resize ? { durationMs: Math.round(Math.max(200, Math.min(a.kind === 'mouse-sequence' || a.kind === 'force-field' ? Number.MAX_SAFE_INTEGER : 10000, duration - a.atMs - (span - originalDuration), desired - a.atMs - (span - originalDuration)))) } : { atMs: Math.round(Math.max(0, Math.min(duration - Math.max(1, span), desired))) }
    setGhost({ id: a.id, action: { ...a, ...g.patch } as DesktopAction }); setGuide(target)
  }
  function finish(e: PointerEvent<HTMLButtonElement>) {
    const g = gesture.current
    if (g?.moved && g.patch) {
      const next = { ...g.action, ...g.patch } as DesktopAction
      if (spec.actions.some(a => a.id !== next.id && a.trackId === next.trackId && overlaps(next, a, desktop))) onMessage('此位置与同轨动作重叠。请先在属性中移至空闲轨道。')
      else onChange(next.id, g.patch)
    }
    cancel(); if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId)
  }
  return <section className="sequence-timeline" style={{ height }} onKeyDown={e => {
    if ((e.target as HTMLElement).closest('input,select,textarea')) return
    if (e.key === 'Escape') { e.stopPropagation(); cancel() }
    if (e.key.toLowerCase() === 's' && !e.ctrlKey && !e.metaKey) { e.preventDefault(); e.stopPropagation(); setSnapping(v => !v) }
  }}>
    <div className="sequence-timeline-heading"><MousePointer2 size={15}/><strong>时间线</strong><small>{spec.actions.length} 个动作</small><button aria-label="时间线吸附" aria-pressed={snapping} className={snapping ? 'selected' : ''} title="吸附到动作边界与播放头 · S 开关 · Alt 暂时关闭" onClick={() => setSnapping(v => !v)}><Magnet size={14}/>吸附</button><button aria-label="视频自动衔接" aria-pressed={videoEditing(spec).autoJoin} className={videoEditing(spec).autoJoin?'selected':''} title="视频增删裁剪时，后续片段与关联动作一起移动" onClick={()=>onAutoJoin(!videoEditing(spec).autoJoin)}>自动衔接</button><span/><button onClick={()=>{baseDuration.current=spec.durationMs;viewDuration.current=spec.durationMs;setZoom(1);onPause();onMessage('时间线已适合窗口')}}>适合窗口</button><ZoomIn size={14}/><Select aria-label="时间线缩放" value={zoom} onChange={e => setZoom(Number(e.target.value))}>{[1,2,4,8].map(n => <option key={n} value={n}>{`${n}×`}</option>)}</Select></div>
    <div className="track-scroll" ref={scroll} onScroll={e=>{const el=e.currentTarget;setViewport(v=>v.left===el.scrollLeft?v:{width:el.clientWidth,left:el.scrollLeft})}}><div className="track-content" style={{ width: `calc(${zoom * duration / baseDuration.current * 100}% - ${(zoom * duration / baseDuration.current-1)*148}px)` }}>
      <div className="track-labels"><span>轨道 / 秒</span><button onClick={() => onSelect()}><Film size={14}/>背景视频</button>{rows.map(row => <div key={row.id} data-track-id={row.id} className="track-label"><i className={`track-dot ${row.group}`}/><span title={row.name}>{row.name}</span><button aria-label={`${row.locked ? '解锁' : '锁定'}${row.name}`} title={row.locked ? '解锁轨道' : '锁定轨道 · 仅防止编辑'} disabled={row.id === 'empty'} onClick={() => onTracks(tracks.map(t => t.id === row.id ? { ...t, locked: !t.locked } : t))}>{row.locked ? <LockKeyhole size={12}/> : <UnlockKeyhole size={12}/>}</button></div>)}<div className="track-label track-add-label">＋ 添加轨道</div></div>
      <div className="track-lanes" ref={lanes} onDragOver={e => { if (e.dataTransfer.types.includes('application/x-too-action')) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; setGuide(coordinate(e.clientX)) } }} onDrop={e => {
        e.preventDefault(); setGuide(undefined)
        const kind = e.dataTransfer.getData('application/x-too-action') as DesktopAction['kind']
        if (kind in actionNames) onAdd(kind, Math.round(coordinate(e.clientX)), e.dataTransfer.getData('application/x-too-preset') || undefined, '__new__')
      }}>
        <div className="sequence-ruler" onPointerDown={e => { e.currentTarget.setPointerCapture(e.pointerId); scrub(e) }} onPointerMove={e => { if (e.currentTarget.hasPointerCapture(e.pointerId)) scrub(e) }} onPointerUp={e => { scrub(e); e.currentTarget.releasePointerCapture(e.pointerId) }}>{ticks.map(t => <span key={t} style={{ left: `${t / duration * 100}%` }}>{seconds(t)}</span>)}<span className="sequence-end-label" style={{left:`${spec.durationMs/duration*100}%`}}>结束 {seconds(spec.durationMs)}s</span></div>
        <VideoTrack viewDuration={duration} spec={spec} assets={assets} selectedId={selectedVideoId} onSelect={onSelectVideo} onChange={onVideoChange} onAdd={onAddVideo} onSeek={onSeek} onPause={onPause} cursor={cursor} snapping={snapping}/>
        {rows.map(row => <div key={row.id} data-track-id={row.id} className={`sequence-track ${row.group} ${row.locked ? 'locked' : ''}`} onPointerDown={e => { if (e.target === e.currentTarget) onSelect() }} onDragOver={e => { if (!row.locked && e.dataTransfer.types.includes('application/x-too-action')) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; setGuide(coordinate(e.clientX)) } }} onDragLeave={() => setGuide(undefined)} onDrop={e => {
          e.preventDefault(); e.stopPropagation(); setGuide(undefined); if (row.locked) return
          const kind = e.dataTransfer.getData('application/x-too-action') as DesktopAction['kind']
          if (!(kind in actionNames)) return
          onAdd(kind, Math.round(coordinate(e.clientX)), e.dataTransfer.getData('application/x-too-preset') || undefined, groupFor({ kind } as DesktopAction) === row.group ? row.id : '__new__')
        }}>
          {!spec.actions.some(a => a.trackId === row.id) && <span className="empty-track">{row.locked ? '轨道已锁定' : '将动作拖到这里'}</span>}
          {spec.actions.filter(a => a.trackId === row.id).map(original => {
            const a = ghost?.id === original.id ? ghost.action : original, span = actionSpan(a, desktop), instant = !span
            const physics = a.kind === 'icons-fall' && a.motion.preset !== 'legacy' && a.style !== 'dissolve'
            return <div key={a.id} className="clip-wrapper">
              {physics && <span className="physics-tail" title="时间窗后继续自然运动，直到离场、静止或后续动作接管" style={{ left: `${(a.atMs + span) / duration * 100}%`, right: `${(duration-spec.durationMs)/duration*100}%` }}/ >}
              <button aria-label={`${actionNames[a.kind]} ${seconds(a.atMs)}秒`} title={`${actionNames[a.kind]} · ${seconds(a.atMs)}s${instant ? ' · 瞬时事件' : ` · ${seconds(span)}s 时间窗`}\n单击选中 · 双击定位开始 · 拖动调整时间`} className={`sequence-clip ${instant ? 'instant-event' : ''} ${a.kind === 'window-move' || a.kind === 'mouse-sequence' ? 'duration-event' : ''} ${selectedId === a.id ? 'selected' : ''} ${spec.actionLinks?.some(l=>l.actionId===a.id&&l.clipId===selectedVideoId)?'linked-selection':''} ${a.atMs + span > spec.durationMs ? 'invalid' : ''} ${ghost?.id === a.id ? 'dragging' : ''} ${a.atMs / duration > .8 ? 'label-before' : ''}`} style={{ left: `${a.atMs / duration * 100}%`, width: instant ? 26 : `${span / duration * 100}%` }} onClick={() => onSelect(a.id)} onDoubleClick={() => { onSelect(a.id); onPause(); onSeek(a.atMs) }} onKeyDown={e => {
                if (row.locked || !['ArrowLeft','ArrowRight'].includes(e.key)) return
                e.preventDefault(); e.stopPropagation()
                const atMs = Math.max(0, Math.min(duration - Math.max(1, span), a.atMs + (e.key === 'ArrowRight' ? 1 : -1) * (e.shiftKey ? 10 : 100)))
                if (!spec.actions.some(other => other.id !== a.id && other.trackId === a.trackId && overlaps({ ...a, atMs }, other, desktop))) onChange(a.id, { atMs })
              }} onPointerDown={e => { e.stopPropagation(); onSelect(a.id); if (e.button !== 0 || row.locked) return; e.currentTarget.setPointerCapture(e.pointerId); gesture.current = { action: original, x: e.clientX, resize: Boolean((e.target as HTMLElement).closest('.clip-resize')), moved: false } }} onPointerMove={move} onPointerUp={finish} onPointerCancel={cancel} onLostPointerCapture={cancel}>
                {instant && <i className="event-diamond"/>}<span>{a.kind === 'force-field' ? forceFieldNames[a.forceType] : a.kind === 'icons-fall' ? motionPresetName(a.motion) : a.kind === 'mouse-sequence' ? mouseActionName(a) : actionNames[a.kind]}</span>{!instant && <><small>{seconds(span)}s</small>{!row.locked && <i className="clip-resize" title="调整动作时间窗"/>}</>}
              </button>
            </div>
          })}
        </div>)}
        <div className="sequence-end" title="演出结束；右侧为空白编辑区，不会播放" style={{left:`calc(${spec.durationMs/duration*100}% - 1px)`}}/><div className="track-drop-new" aria-label="拖放动作自动创建轨道" onDragOver={e => { if (e.dataTransfer.types.includes('application/x-too-action')) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; setGuide(coordinate(e.clientX)); e.currentTarget.classList.add('drag-over') } }} onDragLeave={e => { setGuide(undefined); e.currentTarget.classList.remove('drag-over') }} onDrop={e => { e.preventDefault(); e.stopPropagation(); setGuide(undefined); e.currentTarget.classList.remove('drag-over'); const kind = e.dataTransfer.getData('application/x-too-action') as DesktopAction['kind']; if (kind in actionNames) onAdd(kind, Math.round(coordinate(e.clientX)), e.dataTransfer.getData('application/x-too-preset') || undefined, '__new__') }}><span>＋ 拖放动作到这里，自动创建轨道</span></div>
        {guide !== undefined && <div className="snap-guide" style={{ left: `${guide / duration * 100}%` }}><span>{seconds(guide)}s</span></div>}
        <button className="sequence-playhead" aria-label={`播放头 ${seconds(cursor)}秒`} title="拖动播放头预览" style={{ left: `${cursor / duration * 100}%` }} onPointerDown={e => { e.stopPropagation(); e.currentTarget.setPointerCapture(e.pointerId); scrub(e) }} onPointerMove={e => { if (e.currentTarget.hasPointerCapture(e.pointerId)) scrub(e) }} onPointerUp={e => { scrub(e); e.currentTarget.releasePointerCapture(e.pointerId) }}><i/></button>
      </div>
    </div></div>
    <div className="timeline-help"><span>单击选中 · 双击定位 · 拖动片段移动 · Esc 取消拖动</span><span>◆ 瞬时动作　 ┄ 物理运动继续</span></div>
  </section>
}
