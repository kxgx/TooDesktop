import { useRef, useState, type PointerEvent } from 'react'
import type { DesktopLayout } from '../../../../packages/contracts/index.ts'
import { transformRegion, type Region, type RegionHandle } from '../../../../packages/events/region-editing.ts'

const handles = { nw: '左上角', n: '上边', ne: '右上角', e: '右边', se: '右下角', s: '下边', sw: '左下角', w: '左边' } as const
type Props = { region: Region; bounds: DesktopLayout['bounds']; view: DesktopLayout['bounds']; count: number; caption?: string; minSize?: number; deferCommit?: boolean; onStart(): void; onChange(region: Region): void }

export function RegionSelection({ region: source, bounds, view, count, caption, minSize = 0, deferCommit = false, onStart, onChange }: Props) {
  const [draft,setDraft]=useState<Region>()
  const region=draft||source
  const gesture = useRef<{ x: number; y: number; region: Region; handle: RegionHandle; scaleX: number; scaleY: number; recorded: boolean; pending?:Region } | undefined>(undefined)
  function start(e: PointerEvent<HTMLDivElement>) {
    if (e.button !== 0) return
    e.preventDefault(); e.stopPropagation(); e.currentTarget.focus(); e.currentTarget.setPointerCapture(e.pointerId)
    const stage = e.currentTarget.parentElement!.getBoundingClientRect()
    gesture.current = { x: e.clientX, y: e.clientY, region: { ...region }, handle: ((e.target as HTMLElement).closest<HTMLElement>('[data-handle]')?.dataset.handle || 'move') as RegionHandle, scaleX: view.width / stage.width / bounds.width, scaleY: view.height / stage.height / bounds.height, recorded: false }
  }
  function cancel() { const g = gesture.current; if (g?.recorded && !deferCommit) onChange(g.region); gesture.current = undefined; setDraft(undefined) }
  return <div className="region-box" tabIndex={0} role="group" aria-label={caption || "图标掉落范围"} aria-describedby={caption ? undefined : "region-help"} data-selected-count={count}
    style={{ left: `${(region.x * bounds.width + bounds.x - view.x) / view.width * 100}%`, top: `${(region.y * bounds.height + bounds.y - view.y) / view.height * 100}%`, width: `${region.width * bounds.width / view.width * 100}%`, height: `${region.height * bounds.height / view.height * 100}%` }}
    onPointerDown={start}
    onPointerMove={e => { const g = gesture.current; if (!g || !e.currentTarget.hasPointerCapture(e.pointerId)) return; const dx = e.clientX - g.x, dy = e.clientY - g.y; if (!g.recorded && Math.hypot(dx, dy) < 2) return; if (!g.recorded) { if(!deferCommit)onStart(); g.recorded = true }; const next=transformRegion(g.region, g.handle, dx * g.scaleX, dy * g.scaleY, Math.max(minSize, 24 * g.scaleX), Math.max(minSize, 24 * g.scaleY));if(deferCommit){g.pending=next;setDraft(next)}else onChange(next) }}
    onPointerUp={e => { if(deferCommit&&gesture.current?.pending){onStart();onChange(gesture.current.pending)}gesture.current = undefined;setDraft(undefined); if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId) }}
    onPointerCancel={cancel} onLostPointerCapture={cancel}
    onKeyDown={e => {
      if (e.key === 'Escape') { e.stopPropagation(); cancel(); return }
      if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return
      e.preventDefault(); e.stopPropagation()
      const stage = e.currentTarget.parentElement!.getBoundingClientRect(), step = e.shiftKey ? 10 : 1
      const handle = ((e.target as HTMLElement).dataset.handle || 'move') as RegionHandle
      onStart(); onChange(transformRegion(region, handle, (e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0) * step * view.width / stage.width / bounds.width, (e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0) * step * view.height / stage.height / bounds.height))
    }}>
    <span className="region-label">{caption || (count ? `${count} 个图标` : '框内没有图标')}</span>
    {Object.entries(handles).map(([handle, label]) => <button key={handle} type="button" className={`region-handle handle-${handle}`} data-handle={handle} aria-label={`调整范围${label}`} title={`拖动调整${label}`}/>)}
  </div>
}
