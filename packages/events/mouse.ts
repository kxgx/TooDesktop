import type { DesktopAction, DesktopLayout, MouseAction, MousePoint } from '../contracts/index.ts'
import { createIconScenePlayer, type IconPose } from './animation.ts'

export type MouseFrame = { x: number; y: number; buttons: number; selection?: { x: number; y: number; width: number; height: number } }
export function mouseFrame(action: MouseAction, time: number): MouseFrame | undefined {
  const ms = time - action.atMs, points = action.points
  if (ms < 0 || ms > action.durationMs || !points.length) return
  // Upper bound preserves simultaneous down/up ordering when scrubbing backwards.
  let lo = 0, hi = points.length
  while (lo < hi) { const mid = (lo + hi) >>> 1; if (points[mid].ms <= ms) lo = mid + 1; else hi = mid }
  const index = Math.max(0, lo - 1), a = points[index], b = points[index + 1] || a
  const t = b.ms > a.ms ? Math.max(0, Math.min(1, (ms - a.ms) / (b.ms - a.ms))) : 0
  const frame: MouseFrame = { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, buttons: a.buttons }
  if (frame.buttons & 1) {
    let start = index
    while (start > 0 && points[start - 1].buttons & 1) start--
    const origin = points[start]
    frame.selection = { x: Math.min(origin.x, frame.x), y: Math.min(origin.y, frame.y), width: Math.abs(origin.x - frame.x), height: Math.abs(origin.y - frame.y) }
  }
  return frame
}
export function retimeMouse(action: MouseAction, durationMs: number) {
  return { durationMs, points: action.points.map(p => ({ ...p, ms: Math.round(p.ms * durationMs / action.durationMs) })) }
}
// Treat the complete label/tile bounds as an icon. Image bounds alone miss labels.
export function pointOnIcon(point: Pick<MousePoint, 'x' | 'y'>, desktop: DesktopLayout) {
  return desktop.iconsVisible && desktop.icons.some(i => point.x * desktop.bounds.width >= i.x && point.x * desktop.bounds.width <= i.x + i.width && point.y * desktop.bounds.height >= i.y && point.y * desktop.bounds.height <= i.y + i.height)
}
export function hitSceneIcon(point: Pick<MousePoint, 'x' | 'y'>, desktop: DesktopLayout, poses: IconPose[]) {
  const x = point.x * desktop.bounds.width, y = point.y * desktop.bounds.height
  return poses.find((p, i) => {
    if (p.opacity <= .01 || p.scale <= .001) return false
    const icon = desktop.icons[i], ox = icon.width / 2, oy = icon.imageSize / 2, angle = -p.rotation * Math.PI / 180
    const dx = x - icon.x - p.x - ox, dy = y - icon.y - p.y - oy
    const localX = (dx * Math.cos(angle) - dy * Math.sin(angle)) / p.scale + ox, localY = (dx * Math.sin(angle) + dy * Math.cos(angle)) / p.scale + oy
    return localX >= 0 && localX <= icon.width && localY >= 0 && localY <= icon.height
  })
}
export function dragStarts(points: MousePoint[], width: number, height: number) {
  const starts: number[] = []
  for (let i = 1; i < points.length; i++) for (const button of [1, 2]) {
    if (!(points[i].buttons & button) || points[i - 1].buttons & button) continue
    for (let j = i + 1; j < points.length; j++) {
      if (Math.hypot((points[j].x - points[i].x) * width, (points[j].y - points[i].y) * height) >= 4) { starts.push(i); break }
      if (!(points[j].buttons & button)) break
    }
  }
  return [...new Set(starts)]
}

// Virtual icons retain their selection after release and continue their physics.
// Selection is visual state only: it never moves/deletes a Shell file.
export function createMouseSelection(actions: DesktopAction[], desktop: DesktopLayout) {
  const clips = actions.filter(a => a.kind === 'mouse-sequence').sort((a, b) => a.atMs - b.atMs)
  if (!clips.length) return () => ({ ids: new Set<string>(), rectangle: undefined })
  const scene = createIconScenePlayer(actions, desktop)
  const plans: { ms: number; ids: Set<string> }[] = []
  const within = (r: { x: number; y: number; width: number; height: number }, poses: IconPose[]) => new Set(poses.filter((p, i) => {
    const icon = desktop.icons[i], x = (icon.x + p.x + icon.width / 2) / desktop.bounds.width, y = (icon.y + p.y + icon.imageSize / 2) / desktop.bounds.height
    return p.opacity > .01 && x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height
  }).map(p => p.id))
  for (const a of clips) {
    let start: MousePoint | undefined
    for (let i = 1; i < a.points.length; i++) {
      const p = a.points[i], previous = a.points[i - 1], ms = a.atMs + p.ms
      if (p.buttons & 1 && !(previous.buttons & 1)) start = p
      if (start && !(p.buttons & 1) && previous.buttons & 1) {
        const poses = scene.evaluate(ms).icons
        const r = { x: Math.min(start.x, p.x), y: Math.min(start.y, p.y), width: Math.abs(start.x - p.x), height: Math.abs(start.y - p.y) }
        const dragged = Math.hypot(r.width * desktop.bounds.width, r.height * desktop.bounds.height) >= 4
        const hit = !dragged && hitSceneIcon(p, desktop, poses)
        plans.push({ ms, ids: dragged ? within(r, poses) : new Set(hit ? [hit.id] : []) }); start = undefined
      }
    }
  }
  return (ms: number, poses: IconPose[]) => {
    const clip = clips.find(a => ms >= a.atMs && ms <= a.atMs + a.durationMs), frame = clip && mouseFrame(clip, ms), rectangle = frame?.selection
    if (rectangle) return { ids: within(rectangle, poses), rectangle }
    const previous = plans.findLast(p => p.ms <= ms)
    return { ids: previous?.ids || new Set<string>(), rectangle: undefined }
  }
}
