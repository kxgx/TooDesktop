import { useEffect, useRef, useState, type PointerEvent } from 'react'
import type { DesktopLayout, MouseAction, MousePoint } from '../../../../packages/contracts/index.ts'
import { moveMouseAnchor } from '../../../../packages/events/mouse-editing.ts'

type Props = { action: MouseAction; desktop: DesktopLayout; view: DesktopLayout['bounds']; pick?: number; onPicked(): void; onChange(points: MousePoint[]): void }
export function MouseTarget({ action, desktop, view, pick, onPicked, onChange }: Props) {
  const root = useRef<HTMLDivElement>(null), gesture = useRef<{ index: number; points: MousePoint[] } | undefined>(undefined)
  const [ghost, setGhost] = useState<MousePoint[]>()
  const points = ghost || action.points, bounds = desktop.bounds
  const display = (p: MousePoint) => ({ x: (p.x * bounds.width + bounds.x - view.x) / view.width * 100, y: (p.y * bounds.height + bounds.y - view.y) / view.height * 100 })
  const cancel = () => { gesture.current = undefined; setGhost(undefined); onPicked() }
  useEffect(() => { const key = (e: KeyboardEvent) => { if (e.key === 'Escape' && (gesture.current || pick !== undefined)) { e.preventDefault(); e.stopPropagation(); cancel() } }; window.addEventListener('keydown', key, true); return () => window.removeEventListener('keydown', key, true) }, [action.id, pick])
  function position(e: PointerEvent) {
    const r = root.current!.getBoundingClientRect()
    return { x: Math.max(0, Math.min(1, (view.x - bounds.x + (e.clientX - r.left) / r.width * view.width) / bounds.width)), y: Math.max(0, Math.min(1, (view.y - bounds.y + (e.clientY - r.top) / r.height * view.height) / bounds.height)) }
  }
  const indices = [...new Set([0, points.length - 1, ...(pick === undefined ? [] : [pick])])]
    .filter((index, _, all) => !all.some(other => other > index && points[other].x === points[index].x && points[other].y === points[index].y))
  return <div ref={root} className={'mouse-target-editor' + (pick === undefined ? '' : ' is-picking')} aria-label="鼠标动作目标" onPointerDown={e => {
    if (e.button !== 0) return
    const handle = (e.target as HTMLElement).closest<HTMLElement>('[data-mouse-point]'), index = handle ? Number(handle.dataset.mousePoint) : pick
    if (index === undefined) return
    e.preventDefault(); e.stopPropagation(); e.currentTarget.setPointerCapture(e.pointerId)
    gesture.current = { index, points: moveMouseAnchor(action.points, index, position(e)) }; setGhost(gesture.current.points)
  }} onPointerMove={e => { if (!gesture.current) return; gesture.current.points = moveMouseAnchor(action.points, gesture.current.index, position(e)); setGhost(gesture.current.points) }} onPointerUp={e => {
    if (!gesture.current) return
    const next = gesture.current.points; gesture.current = undefined; setGhost(undefined); e.currentTarget.releasePointerCapture(e.pointerId)
    if (JSON.stringify(next) !== JSON.stringify(action.points)) onChange(next)
    onPicked()
  }} onPointerCancel={cancel} onLostPointerCapture={() => { if (gesture.current) cancel() }}>
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true"><polyline points={points.map(p => { const d = display(p); return `${d.x},${d.y}` }).join(' ')}/></svg>
    {indices.map(index => { const p = display(points[index]); return <button key={index} data-mouse-point={index} aria-label={index === 0 ? '拖动鼠标起点' : index === points.length - 1 ? '拖动鼠标终点' : '拖动鼠标关键点'} style={{ left: `${p.x}%`, top: `${p.y}%` }} title="拖动定位；方向键微调" onKeyDown={e => {
      if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return
      e.preventDefault(); e.stopPropagation(); const step = e.shiftKey ? .01 : .001, p = points[index]
      onChange(moveMouseAnchor(action.points, index, { x: Math.max(0, Math.min(1, p.x + (e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0))), y: Math.max(0, Math.min(1, p.y + (e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0))) }))
    }}><span>{indices.length === 1 ? '目标' : index === 0 ? '起点' : index === points.length - 1 ? '终点' : `点 ${index + 1}`}</span></button> })}
    {pick !== undefined && <div className="mouse-target-hint">点击画面设置位置 · Esc 取消</div>}
  </div>
}
