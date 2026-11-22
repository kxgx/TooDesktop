import type { DesktopLayout, MouseAction, MousePoint } from '../contracts/index.ts'
import { dragStarts } from './mouse.ts'

export const mouseTools = [
  { id: 'move', name: '移动鼠标' }, { id: 'left', name: '左键点击' },
  { id: 'right', name: '右键点击' }, { id: 'double', name: '左键双击' },
  { id: 'drag', name: '框选拖动' }, { id: 'chord', name: '组合按键' }
] as const
export type MouseTool = typeof mouseTools[number]['id']
export function createMouseTool(tool: MouseTool, atMs: number, availableMs: number, desktop: DesktopLayout): MouseAction {
  const durationMs = Math.min(availableMs, ['left', 'right', 'double'].includes(tool) ? 400 : 1000)
  if (durationMs < 200) throw Error('此处没有足够时间放置鼠标动作。')
  const b = desktop.bounds, w = desktop.displays.find(d => d.primary)?.workArea || desktop.primary
  const start = { x: (w.x - b.x + w.width * .6) / b.width, y: (w.y - b.y + w.height * .3) / b.height }
  const end = { x: (w.x - b.x + w.width * .8) / b.width, y: (w.y - b.y + w.height * .6) / b.height }
  const point = (fraction: number, buttons: number, position = start): MousePoint => ({ ms: Math.round(fraction * durationMs), ...position, buttons })
  let points: MousePoint[]
  switch (tool) {
    case 'move': points = [point(0, 0), point(1, 0, end)]; break
    case 'left': case 'right': { const bit = tool === 'left' ? 1 : 2; points = [point(0, 0), point(.2, bit), point(.5, 0), point(1, 0)]; break }
    case 'double': points = [point(0, 0), point(.15, 1), point(.3, 0), point(.5, 1), point(.65, 0), point(1, 0)]; break
    case 'drag': points = [point(0, 0), point(.1, 1), point(.9, 1, end), point(.95, 0, end), point(1, 0, end)]; break
    case 'chord': points = [point(0, 0), point(.1, 1), point(.2, 3), point(.8, 3, end), point(.85, 2, end), point(.95, 0, end), point(1, 0, end)]; break
  }
  return { id: crypto.randomUUID(), kind: 'mouse-sequence', atMs, durationMs, points }
}
export function mouseActionName(action: MouseAction) {
  const edges = action.points.filter((p, i) => i && p.buttons !== action.points[i - 1].buttons).map(p => p.buttons)
  if (edges.includes(3)) return '组合按键'
  if (dragStarts(action.points, 2560, 1440).length) return '框选拖动'
  if (!edges.length) return '移动鼠标'
  if (edges.join() === '1,0') return '左键点击'
  if (edges.join() === '2,0') return '右键点击'
  if (edges.join() === '1,0,1,0') return '左键双击'
  return '鼠标操作'
}
// Move an anchor and its stationary button edges together. A click must not
// accidentally become a drag when its target is edited in the monitor.
export function moveMouseAnchor(points: MousePoint[], index: number, position: Pick<MousePoint, 'x' | 'y'>) {
  const anchor = points[index]
  return points.map(p => p.x === anchor.x && p.y === anchor.y ? { ...p, x: position.x, y: position.y } : p)
}
export function insertMousePoint(action: MouseAction, index: number) {
  const a = action.points[index], b = action.points[index + 1]
  if (!b || action.points.length >= 2048) return action.points
  const point = { ms: Math.round((a.ms + b.ms) / 2), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, buttons: a.buttons }
  return [...action.points.slice(0, index + 1), point, ...action.points.slice(index + 1)]
}
