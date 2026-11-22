import { useEffect, useRef, useState, type MouseEvent } from 'react'
import { createPortal } from 'react-dom'
import { Check, Pause, Play, X } from 'lucide-react'
import type { DesktopLayout, MouseAction, MousePoint } from '../../../../packages/contracts/index.ts'
import { dragStarts } from '../../../../packages/events/mouse.ts'

type Bounds = DesktopLayout['bounds']
type Props = { atMs: number; endMs: number; desktop: DesktopLayout; view: Bounds; getTime(): number; onStart(): void; onPause(): void; onFinish(action?: MouseAction, message?: string): void; blocked(point: MousePoint, ms: number, drag: boolean): string | undefined }
// DOM-only recording. This component has no IPC / input-injection capability.
export function MouseRecorder({ atMs, endMs, desktop, view, getTime, onStart, onPause, onFinish, blocked }: Props) {
  const surface = useRef<HTMLDivElement>(null), box = useRef<HTMLDivElement>(null), points = useRef<MousePoint[]>([])
  const active = useRef(false), finished = useRef(false), lastUi = useRef(0), origin = useRef<MousePoint | undefined>(undefined), pressed = useRef(0)
  const pointer = useRef<MousePoint>({ ms: 0, x: (view.x - desktop.bounds.x + view.width * .6) / desktop.bounds.width, y: (view.y - desktop.bounds.y + view.height * .4) / desktop.bounds.height, buttons: 0 })
  const [phase, setPhase] = useState<'ready' | 'recording' | 'paused'>('ready'), [elapsed, setElapsed] = useState(0), [notice, setNotice] = useState('')
  const [controls, setControls] = useState<Element | null>(null)
  const callbacks = useRef({ getTime, onStart, onPause, onFinish, blocked }); callbacks.current = { getTime, onStart, onPause, onFinish, blocked }
  const time = () => Math.round(Math.max(0, Math.min(endMs - atMs, callbacks.current.getTime() - atMs)))
  function pauseTake(note = '') {
    if (!active.current || finished.current) return
    if (points.current.length >= 2046) { finish(true); return }
    callbacks.current.onPause(); active.current = false
    const ms = Math.max(time(), points.current.at(-1)?.ms || 0)
    points.current.push({ ...pointer.current, ms, buttons: 0 })
    pressed.current = 0; origin.current = undefined
    if (box.current) box.current.style.display = 'none'
    setElapsed(ms); setPhase('paused'); setNotice(note)
  }
  function toggle() {
    if (finished.current) return
    if (active.current) { pauseTake(); return }
    if (points.current.length >= 2046) { finish(true); return }
    if (pointer.current.buttons) { setNotice('请先松开鼠标按键，再继续录制。'); return }
    const p = { ...pointer.current, ms: points.current.length ? time() : 0, buttons: 0 }
    points.current.push(p); active.current = true; setNotice(''); setPhase('recording'); callbacks.current.onStart()
  }
  function finish(save: boolean, message?: string) {
    if (finished.current) return
    callbacks.current.onPause()
    finished.current = true
    const p = points.current, stoppedAt = Math.min(endMs - atMs, Math.max(time(), p.at(-1)?.ms || 0)), durationMs = Math.max(200, stoppedAt)
    if (save && p.length) {
      p.push({ ...p.at(-1)!, ms: stoppedAt, buttons: 0 })
      if (stoppedAt < durationMs) p.push({ ...p.at(-1)!, ms: durationMs })
      for (const i of dragStarts(p, desktop.bounds.width, desktop.bounds.height)) {
        const reason = callbacks.current.blocked(p[i], atMs + p[i].ms, true)
        if (reason) { callbacks.current.onFinish(undefined, reason + '，本次录制未保存。'); return }
      }
      callbacks.current.onFinish({ id: crypto.randomUUID(), kind: 'mouse-sequence', atMs, durationMs, points: p })
    } else callbacks.current.onFinish(undefined, message)
  }
  function point(e: MouseEvent): MousePoint {
    const r = surface.current!.getBoundingClientRect(), b = desktop.bounds
    return { ms: time(), x: Math.max(0, Math.min(1, (view.x - b.x + (e.clientX - r.left) / r.width * view.width) / b.width)), y: Math.max(0, Math.min(1, (view.y - b.y + (e.clientY - r.top) / r.height * view.height) / b.height)), buttons: e.buttons & 3 }
  }
  function record(e: MouseEvent) {
    e.preventDefault(); e.stopPropagation()
    if (finished.current) return
    const bounds = surface.current!.getBoundingClientRect()
    if (e.clientX < bounds.left || e.clientX > bounds.right || e.clientY < bounds.top || e.clientY > bounds.bottom) { pauseTake('已离开画面，录制暂停。'); return }
    pointer.current = point(e)
    if (!active.current) return
    const p = point(e), previous = points.current.at(-1)!
    const down = p.buttons & ~pressed.current
    if (down) {
      const reason = callbacks.current.blocked(p, atMs + p.ms, false)
      if (reason) { finish(false, reason + '，本次录制未保存。'); return }
      if (!pressed.current) origin.current = p
    }
    if (origin.current && pressed.current && Math.hypot((p.x - origin.current.x) * desktop.bounds.width, (p.y - origin.current.y) * desktop.bounds.height) >= 4) {
      const reason = callbacks.current.blocked(origin.current, atMs + origin.current.ms, true)
      if (reason) { finish(false, reason + '，请从空白处重新录制。'); return }
    }
    if (p.buttons === previous.buttons && p.ms - previous.ms < 16) return
    p.ms = Math.max(previous.ms, p.ms); points.current.push(p); pressed.current = p.buttons
    if (!p.buttons) origin.current = undefined
    const start = origin.current, s = box.current
    if (s) {
      s.style.display = start && p.buttons & 1 ? 'block' : 'none'
      if (start) { const b = desktop.bounds; Object.assign(s.style, { left: `${(Math.min(start.x, p.x) * b.width + b.x - view.x) / view.width * 100}%`, top: `${(Math.min(start.y, p.y) * b.height + b.y - view.y) / view.height * 100}%`, width: `${Math.abs(start.x - p.x) * b.width / view.width * 100}%`, height: `${Math.abs(start.y - p.y) * b.height / view.height * 100}%` }) }
    }
    if (points.current.length >= 2046) finish(true)
  }
  useEffect(() => {
    setControls(document.querySelector('.mouse-record-controls'))
    const locked = [...document.querySelectorAll<HTMLElement>('.studio-sidebar,#workspace-title,#workspace-actions,.sequence-library,.sequence-inspector,.sequence-timeline,.sequence-preview-controls,.preview-heading,.stage-note,.panel-resizer,.range-context .stage-tools,.range-context>button:not(.mouse-record-button)')].map(element => ({ element, inert: element.inert }))
    for (const item of locked) item.element.inert = true
    let frame = 0
    const tick = (now: number) => { if (active.current && !finished.current) { if (now - lastUi.current > 100) { lastUi.current = now; setElapsed(time()) }; if (time() >= endMs - atMs) finish(true) }; frame = requestAnimationFrame(tick) }
    frame = requestAnimationFrame(tick)
    const key = (e: KeyboardEvent) => { if ((e.target as HTMLElement)?.closest('.mouse-record-controls button') && e.code !== 'Escape') return; if (['Space', 'Enter', 'Escape'].includes(e.code) && !e.repeat) { e.preventDefault(); e.stopImmediatePropagation(); if (e.code === 'Space') toggle(); else finish(e.code === 'Enter') } }
    const blur = () => pauseTake('窗口失去焦点，录制已暂停。')
    const stop = () => finish(true)
    window.addEventListener('keydown', key, true); window.addEventListener('blur', blur); window.addEventListener('too-mouse-record-stop', stop)
    return () => { cancelAnimationFrame(frame); window.removeEventListener('keydown', key, true); window.removeEventListener('blur', blur); window.removeEventListener('too-mouse-record-stop', stop); for (const item of locked) item.element.inert = item.inert }
  }, [])
  return <><div ref={surface} className="mouse-record-surface" data-phase={phase} aria-label="鼠标录制区域" onMouseEnter={record} onMouseDown={record} onMouseMove={record} onMouseUp={record} onPointerDown={e => { e.stopPropagation(); e.currentTarget.setPointerCapture(e.pointerId) }} onPointerMove={e => e.stopPropagation()} onPointerUp={e => { e.stopPropagation(); if (!e.buttons && e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId) }} onPointerCancel={() => pauseTake('操作中断，录制已暂停。')} onContextMenu={e => { e.preventDefault(); e.stopPropagation() }}>
    <div ref={box} className="mouse-marquee"/><div className="mouse-record-caption">{notice || (phase === 'ready' ? '先把鼠标放到起点，再按空格开始' : phase === 'paused' ? '已暂停 · 准备好后按空格继续' : '录制中 · 空格暂停')}<span>Enter 完成 · Esc 放弃 · 框选从空白处开始</span></div>
  </div>{controls && createPortal(<><button className={phase === 'recording' ? 'recording' : ''} aria-label={phase === 'recording' ? '暂停鼠标录制' : phase === 'paused' ? '继续鼠标录制' : '开始鼠标录制'} onClick={toggle}>{phase === 'recording' ? <Pause size={14}/> : <Play size={14}/>}<span>{phase === 'recording' ? '暂停' : phase === 'paused' ? '继续' : '开始'}</span></button><output aria-label="已录制时长">{(elapsed / 1000).toFixed(1)}s</output><button aria-label="完成鼠标录制" disabled={phase === 'ready'} onClick={() => finish(true)}><Check size={14}/>完成</button><button aria-label="取消鼠标录制" title="放弃本次录制 · Esc" onClick={() => finish(false)}><X size={14}/>取消</button></>, controls)}</>
}
