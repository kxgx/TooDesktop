import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef } from 'react'
import type { DesktopAction, DesktopLayout } from '../../../../packages/contracts/index.ts'
import { mouseFrame } from '../../../../packages/events/mouse.ts'
export type MouseLayerHandle = { update(ms: number): void }
export const MouseLayer = forwardRef<MouseLayerHandle, { actions: DesktopAction[]; desktop: DesktopLayout; currentMs: number }>(function MouseLayer({ actions, desktop, currentMs }, ref) {
  const cursor = useRef<SVGSVGElement>(null), selection = useRef<HTMLDivElement>(null)
  const clips = useMemo(() => actions.filter(a => a.kind === 'mouse-sequence'), [actions])
  const update = useCallback((ms: number) => {
    const clip = clips.find(a => ms >= a.atMs && ms <= a.atMs + a.durationMs), f = clip && mouseFrame(clip, ms)
    const c = cursor.current, s = selection.current
    if (c) { c.style.display = f ? 'block' : 'none'; if (f) { c.style.left = `${f.x * 100}%`; c.style.top = `${f.y * 100}%`; c.dataset.buttons = String(f.buttons); c.setAttribute('aria-label', `鼠标预览 · ${f.buttons & 1 ? '左键按住 ' : ''}${f.buttons & 2 ? '右键按住' : ''}`) } }
    if (s) { const r = f?.selection; s.style.display = r && r.width * desktop.bounds.width >= 4 ? 'block' : 'none'; if (r) Object.assign(s.style, { left: `${r.x * 100}%`, top: `${r.y * 100}%`, width: `${r.width * 100}%`, height: `${r.height * 100}%` }) }
  }, [clips, desktop])
  useImperativeHandle(ref, () => ({ update }), [update])
  useEffect(() => update(currentMs), [update, currentMs])
  return <div className="mouse-preview-layer"><div ref={selection} hidden className="mouse-marquee"/><svg ref={cursor} className="recorded-cursor" width="24" height="30" viewBox="0 0 24 30"><path d="M2 1 L2 23 L8 17 L13 28 L18 25 L13 15 L22 15 Z"/><circle cx="18" cy="5" r="4"/></svg></div>
})
