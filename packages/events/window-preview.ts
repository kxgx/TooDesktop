import type { DesktopAction, WindowAction } from '../contracts/index.ts'

export function windowPreview(actions: DesktopAction[], time: number) {
  let visible = false, mode = 'normal', rect = { x: .2, y: .15, width: .6, height: .65 }, normal = { ...rect }
  let motion: { from: typeof rect; action: WindowAction } | undefined
  const advance = (ms: number) => {
    if (!motion) return
    let t = Math.max(0, Math.min(1, (ms - motion.action.atMs) / motion.action.durationMs))
    if (motion.action.easing === 'smooth') t = t * t * (3 - 2 * t)
    for (const key of ['x', 'y', 'width', 'height'] as const) rect[key] = motion.from[key] + (motion.action.bounds[key] - motion.from[key]) * t
    normal = { ...rect }
  }
  for (const action of actions.map((a, i) => ({ a, i })).sort((a, b) => a.a.atMs - b.a.atMs || a.i - b.i).map(item => item.a)) {
    if (action.atMs > time) break
    if (!action.kind.startsWith('window-')) continue
    advance(action.atMs); motion = undefined
    const a = action as WindowAction
    switch (a.kind) {
      case 'window-open': visible = true; mode = 'normal'; rect = { ...a.bounds }; normal = { ...rect }; break
      case 'window-close': visible = false; break
      case 'window-minimize': visible = false; mode = 'minimized'; break
      case 'window-maximize': visible = true; mode = 'maximized'; rect = { x: 0, y: 0, width: 1, height: 1 }; break
      case 'window-restore': visible = true; mode = 'normal'; rect = { ...normal }; break
      case 'window-move': visible = true; if (mode !== 'normal') rect = { ...normal }; mode = 'normal'; motion = { from: { ...rect }, action: a }; break
    }
  }
  advance(time)
  return { visible, mode, bounds: rect }
}
