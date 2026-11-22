/** Presentation-only motor: never invokes desktop playback or renders through React per frame. */
type Spring = { x: number; v: number; to: number }
const spring = (x = 0): Spring => ({ x, v: 0, to: x })
const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v))
export const wardrobeAngle = (v: number) => ((v + 180) % 360 + 360) % 360 - 180
export const WARDROBE_PLAYBACK_RATE = .5
export const wardrobeViews = { front: { name: '平视', x: 0, y: 0 }, high: { name: '微俯', x: 8, y: 3 }, side: { name: '斜侧', x: 3, y: -16 } } as const
export const wardrobeIntensities = { gentle: { name: '轻柔', strength: .65 }, standard: { name: '标准', strength: 1 }, lively: { name: '活泼', strength: 1.25 } } as const
export type WardrobeView = keyof typeof wardrobeViews
export type WardrobeIntensity = keyof typeof wardrobeIntensities
const done = (s: Spring) => Math.abs(s.to - s.x) < .02 && Math.abs(s.v) < .03
function step(s: Spring, dt: number, k: number, damping: number) {
  s.v += (k * (s.to - s.x) - damping * s.v) * dt
  s.x += s.v * dt
}
export class WardrobeMotion {
  readonly motor = spring(4)
  readonly upper = spring()
  readonly lower = spring()
  readonly upperArrival = spring()
  readonly lowerArrival = spring()
  readonly dolly = spring()
  readonly panX = spring()
  readonly panY = spring()
  readonly drawer = spring(1)
  private idleTime = 0
  private idleBlend = 1
  visible: string
  desired: string
  turning = false
  view: WardrobeView = 'front'
  intensity: WardrobeIntensity = 'lively'
  private swapPending = false
  constructor(id: string, readonly playbackRate = WARDROBE_PLAYBACK_RATE) { this.visible = this.desired = id }
  private exchange() {
    this.visible = this.desired
    this.swapPending = false
    for (const s of [this.upperArrival, this.lowerArrival]) { s.x = s.to = 1; s.v = 0 }
  }
  setView(view: WardrobeView) { this.view = view; this.panX.to = wardrobeViews[view].y; this.panY.to = wardrobeViews[view].x }
  setDrawer(open: boolean, immediate = false) {
    this.drawer.to = open ? 1 : 0
    if (immediate) { this.drawer.x = this.drawer.to; this.drawer.v = 0 }
  }
  settle(id = this.desired) {
    this.visible = this.desired = id
    this.motor.x = this.motor.to = 4; this.motor.v = 0
    for (const s of [this.upper, this.lower, this.upperArrival, this.lowerArrival, this.dolly, this.panX, this.panY]) s.x = s.v = s.to = 0
    this.setView(this.view); this.panX.x = this.panX.to; this.panY.x = this.panY.to
    this.turning = this.swapPending = false
    this.drawer.x = this.drawer.to; this.drawer.v = 0
  }
  select(id: string, replay = false) {
    if (id === this.desired && !replay) return
    this.desired = id
    this.swapPending = true
    if (!this.turning) this.motor.to = Math.round((this.motor.x - 4) / 360) * 360 + 364
    else if (id === this.visible && !replay) {
      this.motor.to = Math.round((this.motor.x - 4) / 360) * 360 + 4
      this.swapPending = false; this.upperArrival.to = this.lowerArrival.to = 0
    }
    else if (Math.abs(wardrobeAngle(this.motor.x)) > 158) this.exchange()
    else if (this.motor.to - this.motor.x < 130) this.motor.to += 360
    this.turning = true
    this.setView(this.view)
  }
  pointer(x: number, y: number) {
    if (this.turning) return
    this.panX.to = wardrobeViews[this.view].y + clamp(x, -.5, .5) * 2
    this.panY.to = wardrobeViews[this.view].x - clamp(y, -.5, .5) * 1.2
  }
  advance(seconds: number) {
    const realDt = clamp(seconds, 0, .032), dt = realDt * this.playbackRate
    this.idleTime += clamp(seconds, 0, .1)
    this.idleBlend += ((this.turning ? 0 : 1) - this.idleBlend) * (1 - Math.exp(-realDt * 9))
    const count = Math.max(1, Math.ceil(dt * 180)), h = dt / count
    for (let i = 0; i < count; i++) {
      step(this.motor, h, 210, 27)
      // Check every integration step so a long frame cannot skip the concealed exchange.
      if (this.swapPending && Math.abs(wardrobeAngle(this.motor.x)) > 158) this.exchange()
      const remaining = Math.abs(this.motor.to - this.motor.x)
      if (remaining < 42) this.upperArrival.to = 0
      if (remaining < 23) this.lowerArrival.to = 0
      const rear = (1 - Math.cos((this.motor.x - 4) * Math.PI / 180)) * .5
      this.dolly.to = 66 * rear * wardrobeIntensities[this.intensity].strength
      this.upper.to = clamp(this.motor.v * .0056, -15, 15)
      this.lower.to = clamp(this.motor.v * .0074, -19, 19)
      step(this.upper, h, 154, 20.6); step(this.lower, h, 103, 18)
      step(this.upperArrival, h, 125, 20); step(this.lowerArrival, h, 105, 18)
      step(this.dolly, h, 130, 22)
      // Pointer/view feedback stays responsive; the 0.5× clock owns only the performance.
      step(this.panX, realDt / count, 160, 25); step(this.panY, realDt / count, 160, 25)
      step(this.drawer, realDt / count, 110, 22)
    }
    if (done(this.motor) && this.visible !== this.desired) { this.motor.to += 360; this.swapPending = true }
    if ([this.motor, this.upper, this.lower, this.upperArrival, this.lowerArrival, this.dolly, this.panX, this.panY].every(done)) {
      this.motor.x = this.motor.to; this.motor.v = 0; this.turning = this.swapPending = false
      for (const s of [this.upper, this.lower, this.upperArrival, this.lowerArrival, this.dolly]) s.x = s.v = s.to = 0
      this.panX.x = this.panX.to; this.panY.x = this.panY.to; this.panX.v = this.panY.v = 0
      if (done(this.drawer)) { this.drawer.x = this.drawer.to; this.drawer.v = 0; return false }
    }
    return true
  }
  frame(width: number, idle = true) {
    const facing = wardrobeAngle(this.motor.x), t = (this.motor.x - 4) * Math.PI / 180
    const side = Math.sin(t), rear = (1 - Math.cos(t)) * .5, depth = wardrobeIntensities[this.intensity].strength
    const scale = clamp(width / 736, .4, 1), a = this.upper.x, b = this.lower.x
    const fanA = 26 * this.upperArrival.x * depth, fanB = 26 * this.lowerArrival.x * depth
    const life = idle ? this.idleBlend : 0, time = this.idleTime
    return {
      drawer: this.drawer.x,
      // Presentation coordinates: +Y down, angles in degrees. The renderer owns conversion to its scene.
      world: { x: 36 * side * scale * depth, y: -side * 6 * depth, z: -44 * rear * depth, ry: this.motor.x + Math.sin(time * .52) * .4 * life, rz: 2 * side * depth },
      camera: { z: -this.dolly.x, rx: this.panY.x - 2.5 * rear * depth, ry: this.panX.x },
      person: { ry: -facing * .3, breath: Math.sin(time * 1.45) * 2.08 * life, sway: Math.sin(time * .73) * .88 * life },
      upper: { x: (a * 1.2 - fanA) * scale, y: (-a * .35 + fanA * .45) * scale - Math.sin(time * 1.13 + .8) * 2.56 * life, ry: -facing * .28 - a * .8, rz: a * .65 + this.upperArrival.x * 6 + Math.sin(time * .71) * 1.5 * life },
      lower: { x: (-b + fanB) * scale, y: (b * .4 - fanB * .45) * scale - Math.sin(time * .91 + 2.7) * 2.16 * life, ry: -facing * .168 + b * .5, rz: -b * .6 - this.lowerArrival.x * 7 - Math.sin(time * .65 + 1) * 1.2 * life }
    }
  }
}
