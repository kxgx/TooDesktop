import { desktopRegion, resolveRegionAction } from './coordinates.ts'
import { createRigidScenePlayer } from './rigid-scene.ts'
import type { DesktopAction, DesktopIcon, DesktopLayout, FallAction, IconMotion } from '../contracts/index.ts'

export const actionNames: Record<DesktopAction['kind'], string> = { 'force-field': '区域力场', 'mouse-sequence': '鼠标操作', 'show-desktop': '显示桌面', 'restore-windows': '恢复窗口', 'hide-icons': '隐藏桌面图标', 'show-icons': '显示桌面图标', 'icons-fall': '图标掉落', 'window-open': '打开此电脑', 'window-close': '关闭此电脑', 'window-move': '移动 / 缩放窗口', 'window-minimize': '最小化此电脑', 'window-maximize': '最大化此电脑', 'window-restore': '还原此电脑' }
export const styleNames = { gravity: '稳定移动', tumble: '持续翻滚', float: '左右漂移', bounce: '增强反弹', dissolve: '缩散消失' }
export const orderNames = { 'left-to-right': '从左到右', 'right-to-left': '从右到左', 'top-to-bottom': '从上到下', 'bottom-to-top': '从下到上', random: '随机顺序', 'center-out': '中心向外' }
type MotionPreset = Exclude<IconMotion['preset'], 'custom'>
type MotionPresetDefinition = { name: string; description: string; motion: IconMotion }
export const motionPresets: Record<MotionPreset, MotionPresetDefinition> = {
  legacy: { name: '经典掉落', description: '沿指定方向平滑移出画面', motion: { preset: 'legacy', emitter: 'directional', speed: 0, angleDeg: 90, spreadDeg: 0, gravity: 1, drag: 0, spin: 0, restitution: .2 } },
  drop: { name: '自由落体', description: '轻微初速，随后受重力加速', motion: { preset: 'drop', emitter: 'directional', speed: .08, angleDeg: 90, spreadDeg: 8, gravity: 1.65, drag: .08, spin: .18, restitution: .18 } },
  explode: { name: '向外炸开', description: '从图标群中心向四周抛射', motion: { preset: 'explode', emitter: 'radial', speed: .65, angleDeg: 0, spreadDeg: 60, gravity: 1.35, drag: .16, spin: 1.4, restitution: .46 } },
  shockwave: { name: '冲击震落', description: '向左右迸开，再被重力拉下', motion: { preset: 'shockwave', emitter: 'horizontal-radial', speed: .85, angleDeg: 0, spreadDeg: 34, gravity: 2.05, drag: .22, spin: 1.05, restitution: .32 } },
  wind: { name: '横风吹散', description: '向右抛出并缓慢下沉', motion: { preset: 'wind', emitter: 'directional', speed: .72, angleDeg: 8, spreadDeg: 28, gravity: .48, drag: .25, spin: .72, restitution: .2 } },
  float: { name: '失重漂浮', description: '低重力下缓慢散开', motion: { preset: 'float', emitter: 'radial', speed: .38, angleDeg: 0, spreadDeg: 60, gravity: .08, drag: .12, spin: .28, restitution: .12 } }
}
export const motionPresetName = (motion: IconMotion) => motion.preset === 'custom' ? '自定义物理' : motionPresets[motion.preset].name
export const sortedActions = (actions: DesktopAction[]) => actions.map((action, index) => ({ action, index })).sort((a, b) => a.action.atMs - b.action.atMs || a.index - b.index).map(a => a.action)
function random(seed: number, id: string) { let h = seed | 0; for (const c of id) h = Math.imul(h ^ c.charCodeAt(0), 16777619); h = Math.imul(h ^ (h >>> 16), 0x85ebca6b); h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35); return ((h ^ (h >>> 16)) >>> 0) / 4294967296 }
export function selectedIcons(action: FallAction, desktop: DesktopLayout): DesktopIcon[] {
  const r = desktopRegion(action, desktop), { width, height } = desktop.bounds
  const result = desktop.icons.filter(icon => { const x = (icon.x + icon.width / 2) / width, y = (icon.y + icon.height / 2) / height; return x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height })
  const centerX = (r.x + r.width / 2) * width, centerY = (r.y + r.height / 2) * height
  const order = (icon: DesktopIcon) => {
    switch (action.order) {
      case 'left-to-right': return icon.x * height + icon.y
      case 'right-to-left': return -icon.x * height + icon.y
      case 'top-to-bottom': return icon.y * width + icon.x
      case 'bottom-to-top': return -icon.y * width + icon.x
      case 'random': return random(action.seed, icon.id)
      case 'center-out': return Math.hypot(icon.x + icon.width / 2 - centerX, icon.y + icon.height / 2 - centerY)
    }
  }
  return result.sort((a, b) => order(a) - order(b) || a.id.localeCompare(b.id))
}
export function actionSpan(action: DesktopAction, desktop?: DesktopLayout) { if (action.kind === 'force-field' || action.kind === 'window-move' || action.kind === 'mouse-sequence') return action.durationMs; return action.kind === 'icons-fall' ? action.durationMs + Math.max(0, (desktop ? selectedIcons(action, desktop).length : 1) - 1) * action.staggerMs : 0 }
export function createAction(kind: DesktopAction['kind'], atMs: number): DesktopAction {
  if (kind === 'force-field') return { id: crypto.randomUUID(), atMs, kind, durationMs: 2000, region: {x:0,y:0,width:1,height:1}, shape:'rectangle', forceType:'directional', strength:2, angleDeg:0, center:{x:.5,y:.5}, feather:.2, damping:4 }
  if (kind === 'mouse-sequence') return { id: crypto.randomUUID(), atMs, kind, durationMs: 1000, points: [{ ms: 0, x: .5, y: .5, buttons: 0 }, { ms: 1000, x: .7, y: .5, buttons: 0 }] }
  if (kind.startsWith('window-')) return { id: crypto.randomUUID(), atMs, kind, target: 'this-pc', bounds: { x: .2, y: .15, width: .6, height: .65 }, durationMs: 1000, easing: 'smooth' } as DesktopAction
  const base = { id: crypto.randomUUID(), atMs, kind }
  return kind === 'icons-fall' ? { ...base, kind, region: { x: 0, y: 0, width: 1, height: 1 }, durationMs: 900, staggerMs: 70, order: 'top-to-bottom', style: 'gravity', direction: 'down', strength: 1, seed: 42, settleAtBottom: false, motion: structuredClone(motionPresets.drop.motion) } : { ...base, kind } as DesktopAction
}
export type IconPose = { id: string; x: number; y: number; rotation: number; scale: number; opacity: number }
type LandingPose = { x: number; y: number; rotation: number }
type DisplayArea = { index: number; left: number; top: number; right: number; bottom: number; height: number }
type Point = { x: number; y: number }
function displayArea(icon: DesktopIcon, desktop: DesktopLayout): DisplayArea {
  const globalX = desktop.bounds.x + icon.x + icon.width / 2, globalY = desktop.bounds.y + icon.y + icon.height / 2
  const index = desktop.displays.findIndex(display => globalX >= display.bounds.x && globalX <= display.bounds.x + display.bounds.width && globalY >= display.bounds.y && globalY <= display.bounds.y + display.bounds.height)
  const area = index >= 0 ? desktop.displays[index].workArea : desktop.bounds, left = area.x - desktop.bounds.x, top = area.y - desktop.bounds.y
  return { index, left, top, right: left + area.width, bottom: top + area.height, height: area.height }
}
function emitterCenter(action: FallAction, desktop: DesktopLayout, selected = selectedIcons(action, desktop)): Point {
  const icons = selected
  if (!icons.length) return { x: (action.region.x + action.region.width / 2) * desktop.bounds.width, y: (action.region.y + action.region.height / 2) * desktop.bounds.height }
  return icons.reduce((center, icon) => ({ x: center.x + (icon.x + icon.width / 2) / icons.length, y: center.y + (icon.y + icon.height / 2) / icons.length }), { x: 0, y: 0 })
}
function launchVelocity(action: FallAction, icon: DesktopIcon, desktop: DesktopLayout, center = emitterCenter(action, desktop)) {
  const area = displayArea(icon, desktop), motion = action.motion
  const iconX = icon.x + icon.width / 2, iconY = icon.y + icon.height / 2
  let angle = motion.angleDeg
  if (motion.emitter === 'radial') {
    const dx = iconX - center.x, dy = iconY - center.y
    angle = Math.abs(dx) + Math.abs(dy) < 1 ? random(action.seed + 41017, icon.id) * 360 - 180 : Math.atan2(dy, dx) * 180 / Math.PI
  } else if (motion.emitter === 'horizontal-radial') {
    angle = iconX < center.x ? 180 : 0
  }
  angle += (random(action.seed + 51031, icon.id) * 2 - 1) * motion.spreadDeg / 2
  const radians = angle * Math.PI / 180, speed = motion.speed * area.height * action.strength
  return { x: Math.cos(radians) * speed, y: Math.sin(radians) * speed, area }
}
function projectedLandingX(action: FallAction, icon: DesktopIcon, launch: ReturnType<typeof launchVelocity>) {
  const { area } = launch
  let x = 0, y = 0, vx = launch.x, vy = launch.y, remaining = 30
  const floor = area.bottom - icon.height - icon.y, gravity = action.motion.gravity * area.height
  while (remaining > 0 && y < floor) {
    const step = Math.min(1 / 60, remaining), decay = Math.exp(-action.motion.drag * step)
    vx *= decay; vy = vy * decay + gravity * step
    x += vx * step; y += vy * step; remaining -= step
    const globalX = icon.x + x
    if (globalX < area.left && vx < 0) { x = area.left - icon.x; vx = -vx * action.motion.restitution }
    if (globalX + icon.width > area.right && vx > 0) { x = area.right - icon.width - icon.x; vx = -vx * action.motion.restitution }
    if (gravity === 0 && Math.abs(vy) < .001 && vy <= 0) break
  }
  return Math.max(area.left, Math.min(Math.max(area.left, area.right - icon.width), icon.x + x))
}
function landingTargets(action: FallAction, desktop: DesktopLayout, icons = selectedIcons(action, desktop), center = emitterCenter(action, desktop, icons)): Map<string, LandingPose> {
  const targets = new Map<string, LandingPose>(), piles = new Map<number, { left: number; right: number; top: number; size: number }[]>()
  for (const icon of icons) {
    const launch = launchVelocity(action, icon, desktop, center), { area } = launch, { index: displayIndex, left, top, right, bottom } = area
    const spread = Math.min(120, icon.width * .65 * action.strength), jitter = (random(action.seed + 17011, icon.id) * 2 - 1) * spread
    const x = action.motion.preset === 'legacy' ? Math.max(left, Math.min(Math.max(left, right - icon.width), icon.x + jitter)) : projectedLandingX(action, icon, launch)
    let y = bottom - icon.height
    const bodyLeft = x + (icon.width - icon.imageSize) / 2, bodyRight = bodyLeft + icon.imageSize
    const pile = piles.get(displayIndex) || []
    for (const placed of pile) if (Math.min(bodyRight, placed.right) - Math.max(bodyLeft, placed.left) > icon.imageSize * .22 && y < placed.top + placed.size && y + icon.imageSize > placed.top) y = Math.min(y, placed.top - icon.imageSize * .72)
    y = Math.max(top, y)
    pile.push({ left: bodyLeft, right: bodyRight, top: y, size: icon.imageSize }); piles.set(displayIndex, pile)
    const rotation = (random(action.seed + 33013, icon.id) * 2 - 1) * Math.min(26, 11 * action.strength)
    targets.set(icon.id, { x, y, rotation })
  }
  return targets
}
function landingTravel(t: number, bounce: boolean) {
  const hit = bounce ? .62 : .74
  if (t < hit) return (t / hit) ** 2
  const rest = (t - hit) / (1 - hit), rebounds = bounce ? 2.5 : 1.5
  return 1 - Math.abs(Math.sin(rest * Math.PI * rebounds)) * (1 - rest) * (bounce ? .24 : .08)
}
function legacyPose(pose: IconPose, action: FallAction, icon: DesktopIcon, desktop: DesktopLayout, t: number, landing: LandingPose | undefined) {
  const r = random(action.seed, icon.id) * 2 - 1
  const distance = action.direction === 'down' ? desktop.bounds.height - icon.y + icon.height : action.direction === 'left' ? icon.x + icon.width : desktop.bounds.width - icon.x + icon.width
  let travel = landing ? landingTravel(t, action.style === 'bounce') : t * t, sway = 0
  switch (action.style) {
    case 'tumble': pose.rotation = (r < 0 ? -1 : 1) * t * Math.max(1, Math.round(2 * action.strength)) * 360; sway = r * t * 150 * action.strength; break
    case 'float': if (!landing) travel = t; sway = Math.sin(t * Math.PI * 3 + r) * t * 150 * action.strength; pose.rotation = Math.sin(t * Math.PI * 4 + r) * 28 * action.strength; break
    case 'bounce': if (!landing) travel = t < 0.55 ? (t / 0.55) ** 2 * 0.68 : 0.68 - Math.sin((t - 0.55) / 0.45 * Math.PI) * 0.25 * action.strength + (t - 0.55) / 0.45 * 0.4; pose.rotation = r * t * 70; break
    case 'dissolve': if (landing) sway = r * t * 24 * action.strength; else { travel = t * 0.16; pose.scale = 1 - t; pose.opacity *= 1 - t; pose.rotation = r * t * 160 * action.strength }; break
    case 'gravity': sway = r * t * 24 * action.strength; break
  }
  if (landing) { pose.x = (landing.x - icon.x) * t + sway * (1 - t); pose.y = (landing.y - icon.y) * travel; pose.rotation += landing.rotation * t }
  else if (action.direction === 'down') { pose.x = sway; pose.y = distance * travel }
  else { pose.x = distance * travel * (action.direction === 'left' ? -1 : 1); pose.y = sway }
}
function physicalPose(pose: IconPose, action: FallAction, icon: DesktopIcon, desktop: DesktopLayout, center: Point, elapsed: number, progress: number, landing: LandingPose | undefined) {
  const motion = action.motion, launch = launchVelocity(action, icon, desktop, center), area = launch.area
  const spinSign = random(action.seed + 61043, icon.id) < .5 ? -1 : 1
  let x = 0, y = 0, vx = launch.x, vy = launch.y, remaining = elapsed
  let rotation = 0, angularVelocity = spinSign * (motion.spin * 360 + (action.style === 'tumble' ? 240 : 0)) * action.strength
  const gravity = motion.gravity * area.height, restitution = motion.restitution
  if (!landing) {
    if (motion.drag > .0001) {
      const decay = Math.exp(-motion.drag * elapsed), travel = (1 - decay) / motion.drag
      x = vx * travel
      y = vy * travel + gravity * (elapsed / motion.drag - travel / motion.drag)
      rotation = angularVelocity * (1 - Math.exp(-motion.drag * .18 * elapsed)) / (motion.drag * .18)
      vx *= decay; vy = vy * decay + gravity / motion.drag * (1 - decay)
    } else {
      x = vx * elapsed
      y = vy * elapsed + gravity * elapsed * elapsed / 2
      rotation = angularVelocity * elapsed
      vy += gravity * elapsed
    }
    const globalX = icon.x + x, globalY = icon.y + y
    const terminal = globalY > area.bottom && vy >= 0
      || globalX + icon.width < area.left && vx <= 0
      || globalX > area.right && vx >= 0
      || gravity === 0 && globalY + icon.height < area.top && vy <= 0
    if (terminal) pose.opacity = 0
  } else {
    const floor = landing.y - icon.y
    let grounded = false
    while (remaining > .000001) {
      const step = Math.min(1 / 120, remaining)
      if (grounded) {
        const groundDecay = Math.exp(-3.4 * step), spinDecay = Math.exp(-5.2 * step)
        vx *= groundDecay; angularVelocity *= spinDecay
        if (Math.abs(vx) < area.height * .0015) vx = 0
        if (Math.abs(angularVelocity) < .75) angularVelocity = 0
        x += vx * step; rotation += angularVelocity * step; y = floor
      } else {
        const decay = Math.exp(-motion.drag * step)
        vx *= decay; vy = vy * decay + gravity * step; angularVelocity *= Math.exp(-motion.drag * .18 * step)
        x += vx * step; y += vy * step; rotation += angularVelocity * step
      }
      const globalX = icon.x + x
      if (globalX < area.left && vx < 0) { x = area.left - icon.x; vx = -vx * restitution; angularVelocity *= .76 }
      if (globalX + icon.width > area.right && vx > 0) { x = area.right - icon.width - icon.x; vx = -vx * restitution; angularVelocity *= .76 }
      if (!grounded && y >= floor && vy > 0) {
        y = floor; vy = -vy * restitution; vx *= .82; angularVelocity *= .72
        if (Math.abs(vy) < area.height * .035) { vy = 0; grounded = true }
      }
      remaining -= step
      if (grounded && vx === 0 && angularVelocity === 0) break
    }
  }
  pose.x = x; pose.y = y; pose.rotation = rotation
  const phase = random(action.seed + 71059, icon.id) * Math.PI * 2
  if (action.style === 'float' && !landing) pose.x += Math.sin(elapsed * 5 + phase) * area.height * .025 * action.strength
  if (action.style === 'bounce') pose.scale = 1 - Math.abs(Math.sin(progress * Math.PI * 4)) * .04 * (1 - progress)
  if (action.style === 'gravity') pose.rotation += (random(action.seed, icon.id) * 2 - 1) * 12 * progress
  if (action.style === 'dissolve' && !landing) { const fade = Math.max(0, 1 - progress); pose.opacity *= fade; pose.scale = .35 + fade * .65 }
}

type PhysicalState = {
  tick: number
  x: number
  y: number
  vx: number
  vy: number
  rotation: number
  angularVelocity: number
  grounded: boolean
  sleeping: boolean
  area: DisplayArea
  floor: number
}
type FallPlan = {
  action: FallAction
  center: Point
  landings?: Map<string, LandingPose>
  physics: Map<string, PhysicalState>
}
type MotionSegment = { start: number; source: DesktopIcon; sourcePose: IconPose; plan: FallPlan }
type IconTransition = { time: number; order: number; segment?: MotionSegment }
type CompiledIcon = { icon: DesktopIcon; transitions: IconTransition[]; current?: MotionSegment; pose: IconPose; generation: number }
type TimelineEvent = { time: number; order: number; kind: 'base'; action: DesktopAction } | { time: number; order: number; kind: 'activate'; action: FallAction; iconId: string; generation: number; plan: FallPlan }
export type IconScene = { compositing: boolean; icons: IconPose[]; desktopShown: boolean }
export type IconScenePlayer = { evaluate(currentMs: number): IconScene; reset(): void }

function initialPhysicalState(plan: FallPlan, icon: DesktopIcon, desktop: DesktopLayout, landing: LandingPose) {
  const launch = launchVelocity(plan.action, icon, desktop, plan.center)
  const spinSign = random(plan.action.seed + 61043, icon.id) < .5 ? -1 : 1
  return {
    tick: 0,
    x: 0,
    y: 0,
    vx: launch.x,
    vy: launch.y,
    rotation: 0,
    angularVelocity: spinSign * (plan.action.motion.spin * 360 + (plan.action.style === 'tumble' ? 240 : 0)) * plan.action.strength,
    grounded: false,
    sleeping: false,
    area: launch.area,
    floor: landing.y - icon.y
  } satisfies PhysicalState
}

function advancePhysicalState(state: PhysicalState, action: FallAction, icon: DesktopIcon, step: number) {
  if (state.sleeping || step <= 0) return
  const { area, floor } = state, motion = action.motion
  if (state.grounded) {
    const groundDecay = Math.exp(-3.4 * step), spinDecay = Math.exp(-5.2 * step)
    state.vx *= groundDecay; state.angularVelocity *= spinDecay
    if (Math.abs(state.vx) < area.height * .0015) state.vx = 0
    if (Math.abs(state.angularVelocity) < .75) state.angularVelocity = 0
    state.x += state.vx * step; state.rotation += state.angularVelocity * step; state.y = floor
  } else {
    const decay = Math.exp(-motion.drag * step)
    state.vx *= decay; state.vy = state.vy * decay + motion.gravity * area.height * step; state.angularVelocity *= Math.exp(-motion.drag * .18 * step)
    state.x += state.vx * step; state.y += state.vy * step; state.rotation += state.angularVelocity * step
  }
  const globalX = icon.x + state.x
  if (globalX < area.left && state.vx < 0) { state.x = area.left - icon.x; state.vx = -state.vx * motion.restitution; state.angularVelocity *= .76 }
  if (globalX + icon.width > area.right && state.vx > 0) { state.x = area.right - icon.width - icon.x; state.vx = -state.vx * motion.restitution; state.angularVelocity *= .76 }
  if (!state.grounded && state.y >= floor && state.vy > 0) {
    state.y = floor; state.vy = -state.vy * motion.restitution; state.vx *= .82; state.angularVelocity *= .72
    if (Math.abs(state.vy) < area.height * .035) { state.vy = 0; state.grounded = true }
  }
  state.sleeping = state.grounded && state.vx === 0 && state.angularVelocity === 0
}

function cachedPhysicalPose(pose: IconPose, plan: FallPlan, icon: DesktopIcon, desktop: DesktopLayout, elapsed: number, progress: number, landing: LandingPose | undefined) {
  const { action } = plan
  if (!landing) { physicalPose(pose, action, icon, desktop, plan.center, elapsed, progress, undefined); return }
  const targetTick = Math.max(0, Math.floor(elapsed * 120 + 1e-7))
  let state = plan.physics.get(icon.id)
  if (!state || targetTick < state.tick) { state = initialPhysicalState(plan, icon, desktop, landing); plan.physics.set(icon.id, state) }
  if (state.sleeping) state.tick = targetTick
  else while (state.tick < targetTick) { advancePhysicalState(state, action, icon, 1 / 120); state.tick++; if (state.sleeping) { state.tick = targetTick; break } }
  const display = { ...state }
  advancePhysicalState(display, action, icon, Math.max(0, elapsed - targetTick / 120))
  pose.x = display.x; pose.y = display.y; pose.rotation = display.rotation
  const phase = random(action.seed + 71059, icon.id) * Math.PI * 2
  if (action.style === 'float') pose.x += Math.sin(elapsed * 5 + phase) * display.area.height * .025 * action.strength
  if (action.style === 'bounce') pose.scale = 1 - Math.abs(Math.sin(progress * Math.PI * 4)) * .04 * (1 - progress)
  if (action.style === 'gravity') pose.rotation += (random(action.seed, icon.id) * 2 - 1) * 12 * progress
}

function applySegment(target: IconPose, segment: MotionSegment, desktop: DesktopLayout, currentMs: number, cached: boolean) {
  const { plan, source, sourcePose, start } = segment, { action } = plan
  target.x = sourcePose.x; target.y = sourcePose.y; target.rotation = sourcePose.rotation; target.scale = sourcePose.scale; target.opacity = sourcePose.opacity
  if (currentMs < start || target.opacity <= 0) return
  const elapsedMs = currentMs - start, progress = Math.min(1, elapsedMs / action.durationMs)
  const local: IconPose = { id: target.id, x: 0, y: 0, rotation: 0, scale: 1, opacity: 1 }
  const landing = plan.landings?.get(source.id)
  if (action.motion.preset === 'legacy') {
    if (progress >= 1) {
      if (landing) { local.x = landing.x - source.x; local.y = landing.y - source.y; local.rotation = landing.rotation }
      else local.opacity = 0
    } else legacyPose(local, action, source, desktop, progress, landing)
  } else if (cached) cachedPhysicalPose(local, plan, source, desktop, elapsedMs / 1000, progress, landing)
  else physicalPose(local, action, source, desktop, plan.center, elapsedMs / 1000, progress, landing)
  target.x += local.x; target.y += local.y; target.rotation += local.rotation; target.scale *= local.scale; target.opacity *= local.opacity
}

function insertEvent(queue: TimelineEvent[], from: number, event: TimelineEvent) {
  let low = from, high = queue.length
  while (low < high) { const middle = (low + high) >>> 1, item = queue[middle]; if (item.time < event.time || item.time === event.time && item.order <= event.order) low = middle + 1; else high = middle }
  queue.splice(low, 0, event)
}

function compileIconTimeline(actions: DesktopAction[], desktop: DesktopLayout) {
  const indexed = actions.map((action, index) => ({ action, index })).sort((a, b) => a.action.atMs - b.action.atMs || a.index - b.index)
  const queue: TimelineEvent[] = indexed.map(({ action, index }) => ({ time: action.atMs, order: index * 2, kind: 'base', action }))
  const entities = new Map<string, CompiledIcon>(desktop.icons.map(icon => [icon.id, { icon, transitions: [], pose: { id: icon.id, x: 0, y: 0, rotation: 0, scale: 1, opacity: desktop.iconsVisible ? 1 : 0 }, generation: 0 }]))
  const plans: FallPlan[] = []
  let visible = desktop.iconsVisible, generation = 0, cursor = 0
  const currentPose = (entity: CompiledIcon, time: number) => {
    const pose: IconPose = { id: entity.icon.id, x: 0, y: 0, rotation: 0, scale: 1, opacity: visible ? 1 : 0 }
    if (entity.current) applySegment(pose, entity.current, desktop, time, false)
    if (!visible) pose.opacity = 0
    entity.pose = pose
    return pose
  }
  while (cursor < queue.length) {
    const event = queue[cursor++]
    if (event.kind === 'activate') {
      const entity = entities.get(event.iconId)
      if (!entity || !visible || entity.generation !== event.generation) continue
      const pose = currentPose(entity, event.time)
      if (pose.opacity <= .001) continue
      const source = { ...entity.icon, x: entity.icon.x + pose.x, y: entity.icon.y + pose.y }
      const segment = { start: event.time, source, sourcePose: { ...pose }, plan: event.plan }
      entity.current = segment
      entity.transitions.push({ time: event.time, order: event.order, segment })
      continue
    }
    const action = event.action
    if (action.kind === 'hide-icons') { visible = false; continue }
    if (action.kind === 'show-icons') {
      visible = true; generation++
      for (const entity of entities.values()) {
        entity.generation = generation; entity.current = undefined
        entity.transitions.push({ time: event.time, order: event.order })
      }
      continue
    }
    if (action.kind !== 'icons-fall' || !visible) continue
    const available = [...entities.values()].flatMap(entity => {
      const pose = currentPose(entity, event.time)
      return pose.opacity > .001 ? [{ ...entity.icon, x: entity.icon.x + pose.x, y: entity.icon.y + pose.y }] : []
    })
    const currentDesktop = { ...desktop, icons: available }
    const selected = selectedIcons(action, currentDesktop), center = emitterCenter(action, desktop, selected)
    const plan: FallPlan = { action, center, landings: action.settleAtBottom ? landingTargets(action, desktop, selected, center) : undefined, physics: new Map() }
    plans.push(plan)
    for (let index = 0; index < selected.length; index++) insertEvent(queue, cursor, { time: action.atMs + index * action.staggerMs, order: event.order + 1, kind: 'activate', action, iconId: selected[index].id, generation, plan })
  }
  return { entities: desktop.icons.map(icon => entities.get(icon.id)!), plans, ordered: indexed.map(item => item.action) }
}

function createCompiledIconScenePlayer(actions: DesktopAction[], desktop: DesktopLayout): IconScenePlayer {
  const compiled = compileIconTimeline(actions, desktop)
  const poses: IconPose[] = desktop.icons.map(icon => ({ id: icon.id, x: 0, y: 0, rotation: 0, scale: 1, opacity: desktop.iconsVisible ? 1 : 0 }))
  let previousMs = -1
  return {
    evaluate(currentMs) {
      if (currentMs < previousMs) for (const plan of compiled.plans) plan.physics.clear()
      previousMs = currentMs
      let visible = desktop.iconsVisible, desktopShown = false, compositing = false
      for (const action of compiled.ordered) {
        if (action.atMs > currentMs) break
        if (action.kind === 'show-desktop') desktopShown = true
        if (action.kind === 'restore-windows') desktopShown = false
        if (action.kind === 'hide-icons') visible = false
        if (action.kind === 'show-icons') visible = true
        if (action.kind === 'icons-fall') compositing = true
      }
      for (let index = 0; index < compiled.entities.length; index++) {
        const entity = compiled.entities[index], pose = poses[index]
        pose.x = 0; pose.y = 0; pose.rotation = 0; pose.scale = 1; pose.opacity = visible ? 1 : 0
        let low = 0, high = entity.transitions.length
        while (low < high) { const middle = (low + high) >>> 1; if (entity.transitions[middle].time <= currentMs) low = middle + 1; else high = middle }
        const transition = entity.transitions[low - 1]
        if (transition?.segment) applySegment(pose, transition.segment, desktop, currentMs, true)
        if (!visible) pose.opacity = 0
      }
      return { compositing, icons: poses, desktopShown }
    },
    reset() { previousMs = -1; for (const plan of compiled.plans) plan.physics.clear() }
  }
}

export function createIconScenePlayer(actions:DesktopAction[],desktop:DesktopLayout):IconScenePlayer {
 actions = actions.map(a => a.kind === 'icons-fall' || a.kind === 'force-field' ? resolveRegionAction(a, desktop) : a)
 if(actions.some(a=>a.kind==='force-field'||a.kind==='icons-fall'&&a.motion.preset!=='legacy'&&a.style!=='dissolve'))return createRigidScenePlayer(actions,desktop,{select:selectedIcons,center:emitterCenter,launch:launchVelocity,random,legacy:createCompiledIconScenePlayer})
 return createCompiledIconScenePlayer(actions,desktop)
}

export function iconScene(actions: DesktopAction[], desktop: DesktopLayout, currentMs: number): IconScene {
  return createIconScenePlayer(actions, desktop).evaluate(currentMs)
}
