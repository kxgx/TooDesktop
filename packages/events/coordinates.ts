import type { DesktopLayout, FallAction, ForceFieldAction } from '../contracts/index.ts'

type SpatialAction = FallAction | ForceFieldAction
export function regionBounds(action: Pick<SpatialAction, 'coordinateSpace'>, desktop: DesktopLayout) {
  return action.coordinateSpace === 'primary' ? desktop.primary : desktop.bounds
}
// Convert once at scene compilation. Shell icons remain in physical virtual-desktop pixels.
export function desktopRegion(action: SpatialAction, desktop: DesktopLayout) {
  if (action.coordinateSpace !== 'primary') return action.region
  const r = action.region, b = desktop.bounds, p = desktop.primary
  return { x: (p.x - b.x + r.x * p.width) / b.width, y: (p.y - b.y + r.y * p.height) / b.height,
    width: r.width * p.width / b.width, height: r.height * p.height / b.height }
}
export function resolveRegionAction<T extends SpatialAction>(action: T, desktop: DesktopLayout): T {
  return action.coordinateSpace === 'primary' ? { ...action, coordinateSpace: 'desktop', region: desktopRegion(action, desktop) } : action
}
