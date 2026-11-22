import { forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef } from 'react'
import type { DesktopAction, DesktopLayout } from '../../../../packages/contracts/index.ts'
import { createMouseSelection } from '../../../../packages/events/mouse.ts'
import { createIconScenePlayer } from '../../../../packages/events/animation.ts'

export type IconLayerHandle = { update(currentMs: number): void }
type Props = { desktop: DesktopLayout; actions: DesktopAction[]; currentMs?: number; preview?: boolean; onReady?(): void; onError?(error: string): void }
type IconPerformance = { updates: number; totalUpdateMs: number; maxUpdateMs: number; styleWrites: number }

// The WorkerW desktop host did not reliably present accelerated canvas frames
// in validation, so icons remain ordinary DOM sprites. Their structure is
// created once; the animation loop changes only transform and opacity.
export const IconLayer = forwardRef<IconLayerHandle, Props>(function IconLayer({ desktop, actions, currentMs, preview = false, onReady, onError }, ref) {
  const marquee = useRef<HTMLDivElement>(null), selected = useRef<Set<string>>(new Set())
  const selection = useMemo(() => createMouseSelection(actions, desktop), [actions, desktop])
  const holder = useRef<HTMLDivElement>(null), stage = useRef<HTMLDivElement>(null)
  const sprites = useRef<(HTMLDivElement | null)[]>([]), images = useRef<(HTMLImageElement | null)[]>([])
  const ready = useRef(false), lastMs = useRef(currentMs ?? 0), lastStyles = useRef<string[]>([])
  const performanceCheck = useRef(new URLSearchParams(window.location.search).has('icon-performance'))
  const metrics = useRef<IconPerformance>({ updates: 0, totalUpdateMs: 0, maxUpdateMs: 0, styleWrites: 0 })
  const player = useMemo(() => createIconScenePlayer(actions, desktop), [actions, desktop])

  const update = useCallback((time: number) => {
    const started = performanceCheck.current ? performance.now() : 0
    lastMs.current = time
    const scene = player.evaluate(time), root = holder.current, surface = stage.current
    if (root) { root.dataset.compositing = String(scene.compositing); root.dataset.frameMs = String(Math.round(time)) }
    if (surface) surface.style.visibility = ready.current && (preview || scene.compositing) ? 'visible' : 'hidden'
    const selectionState = selection(time, scene.icons), box = marquee.current
    if (box) { const r = selectionState.rectangle; box.style.display = r ? 'block' : 'none'; if (r) Object.assign(box.style, { left: `${r.x * desktop.bounds.width}px`, top: `${r.y * desktop.bounds.height}px`, width: `${r.width * desktop.bounds.width}px`, height: `${r.height * desktop.bounds.height}px` }) }
    for (let index = 0; index < scene.icons.length; index++) {
      const node = sprites.current[index]
      if (!node) continue
      const pose = scene.icons[index]
      if (selectionState.ids.has(pose.id) !== selected.current.has(pose.id)) node.classList.toggle('mouse-selected', selectionState.ids.has(pose.id))
      const transform = `translate3d(${pose.x.toFixed(2)}px,${pose.y.toFixed(2)}px,0) rotate(${pose.rotation.toFixed(2)}deg) scale(${pose.scale.toFixed(4)})`
      const opacity = pose.opacity.toFixed(4), signature = `${transform}|${opacity}`
      if (lastStyles.current[index] === signature) continue
      lastStyles.current[index] = signature
      node.style.transform = transform
      node.style.opacity = opacity
      if (performanceCheck.current) metrics.current.styleWrites++
    }
    selected.current = selectionState.ids
    if (performanceCheck.current) { const elapsed = performance.now() - started; metrics.current.updates++; metrics.current.totalUpdateMs += elapsed; metrics.current.maxUpdateMs = Math.max(metrics.current.maxUpdateMs, elapsed) }
  }, [player, preview, selection])

  useImperativeHandle(ref, () => ({ update }), [update])
  useLayoutEffect(() => { lastStyles.current = []; update(currentMs ?? lastMs.current) }, [player, update])
  useEffect(() => { if (currentMs !== undefined) update(currentMs) }, [currentMs, update])
  useEffect(() => {
    const element = holder.current, surface = stage.current
    if (!element || !surface) return
    const resize = new ResizeObserver(() => { surface.style.transform = `scale(${element.clientWidth / desktop.bounds.width})` })
    resize.observe(element); surface.style.transform = `scale(${element.clientWidth / desktop.bounds.width})`
    return () => resize.disconnect()
  }, [desktop])
  useEffect(() => {
    let disposed = false
    ready.current = false
    if (stage.current) stage.current.style.visibility = 'hidden'
    void Promise.all(images.current.slice(0, desktop.icons.length).map(image => image ? image.decode() : Promise.reject(new Error('missing icon image'))))
      .then(() => { if (!disposed) { ready.current = true; update(lastMs.current); onReady?.() } })
      .catch(error => { if (!disposed) onError?.(`图标画面加载失败：${error}`) })
    return () => { disposed = true }
  }, [desktop, update])
  useEffect(() => {
    if (!performanceCheck.current) return
    const target = window as typeof window & { __tooIconPerformance?: IconPerformance }
    target.__tooIconPerformance = metrics.current
    return () => { delete target.__tooIconPerformance }
  }, [])

  return <div className="icon-compositor" ref={holder} aria-label="桌面图标动画" data-compositing="false" data-frame-ms={Math.round(currentMs ?? 0)}>
    <div className="icon-sprite-stage" ref={stage} style={{ width: desktop.bounds.width, height: desktop.bounds.height, visibility: 'hidden' }}>
      <div ref={marquee} className="mouse-marquee compositor-marquee"/>
      {desktop.icons.map((icon, index) => {
        const font = Math.max(11, Math.round(icon.imageSize / 4))
        return <div ref={node => { sprites.current[index] = node }} key={icon.id} className="desktop-icon-sprite" data-icon={icon.id} style={{ left: icon.x, top: icon.y, width: icon.width, height: icon.height, transform: 'translate3d(0,0,0) rotate(0deg) scale(1)', transformOrigin: `${icon.width / 2}px ${icon.imageSize / 2}px`, opacity: desktop.iconsVisible ? 1 : 0 }}>
          <img ref={node => { images.current[index] = node }} src={icon.image} alt="" draggable={false} decoding="async" style={{ width: icon.imageSize, height: icon.imageSize }}/>
          <span style={{ fontSize: font, lineHeight: `${font + 3}px` }}>{icon.name}</span>
        </div>
      })}
    </div>
  </div>
})
