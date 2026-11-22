import type { DesktopLayout, FallAction } from '../contracts/index.ts'

export type Region = FallAction['region']
export type RegionHandle = 'move' | 'n' | 's' | 'e' | 'w' | 'nw' | 'ne' | 'sw' | 'se'
const clamp = (n: number, min: number, max: number) => Math.max(min, Math.min(max, n))

export function viewRegion(bounds: DesktopLayout['bounds'], view: DesktopLayout['bounds']): Region {
  return { x: (view.x - bounds.x) / bounds.width, y: (view.y - bounds.y) / bounds.height, width: view.width / bounds.width, height: view.height / bounds.height }
}

// Give a newly inserted action an obvious, editable box near the first visible
// icons. Existing drafts keep their region exactly as authored.
export function initialRegion(desktop: DesktopLayout, view: DesktopLayout['bounds']): Region {
  const v = viewRegion(desktop.bounds, view)
  const icons = desktop.icons.filter(i => {
    const x = (i.x + i.width / 2) / desktop.bounds.width, y = (i.y + i.height / 2) / desktop.bounds.height
    return x >= v.x && x <= v.x + v.width && y >= v.y && y <= v.y + v.height
  }).sort((a, b) => a.x - b.x || a.y - b.y)
  const first = icons[0], width = v.width * .32, height = v.height * .76
  const x = first ? (first.x + first.width / 2) / desktop.bounds.width - v.width * .035 : v.x + v.width * .12
  const y = first ? (first.y + first.height / 2) / desktop.bounds.height - v.height * .06 : v.y + v.height * .12
  return { x: clamp(x, v.x, v.x + v.width - width), y: clamp(y, v.y, v.y + v.height - height), width, height }
}

export function transformRegion(region: Region, handle: RegionHandle, dx: number, dy: number, minWidth = .001, minHeight = .001): Region {
  if (handle === 'move') return { ...region, x: clamp(region.x + dx, 0, 1 - region.width), y: clamp(region.y + dy, 0, 1 - region.height) }
  const minW = Math.min(region.width, minWidth), minH = Math.min(region.height, minHeight)
  let left = region.x, right = left + region.width, top = region.y, bottom = top + region.height
  if (handle.includes('w')) left = clamp(left + dx, 0, right - minW)
  if (handle.includes('e')) right = clamp(right + dx, left + minW, 1)
  if (handle.includes('n')) top = clamp(top + dy, 0, bottom - minH)
  if (handle.includes('s')) bottom = clamp(bottom + dy, top + minH, 1)
  return { x: left, y: top, width: right - left, height: bottom - top }
}
