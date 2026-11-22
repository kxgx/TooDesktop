import { describe, expect, it } from 'vitest'
import { WardrobeMotion, wardrobeAngle } from '../apps/desktop/renderer/src/wardrobe-motion.ts'

function finish(m: WardrobeMotion) { for (let n = 0; n < 480; n++) if (!m.advance(1 / 120)) return; throw Error('Wardrobe motor did not sleep') }
describe('wardrobe spatial transition', () => {
  it('keeps the old outfit visible until the rear hides the image, then settles and sleeps', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport')
    let exchanges = 0
    for (let n = 0; n < 480; n++) {
      const before = m.visible, moving = m.advance(1 / 120)
      if (m.visible !== before) { exchanges++; expect(Math.abs(wardrobeAngle(m.motor.x))).toBeGreaterThan(158) }
      if (!moving) break
    }
    expect(exchanges).toBe(1); expect(m.visible).toBe('sport')
    expect(wardrobeAngle(m.motor.x)).toBeCloseTo(4, 2); expect(m.turning).toBe(false)
    expect(m.advance(1 / 60)).toBe(false)
  })
  it('redirects without teleporting or zeroing velocity and ends at the latest outfit', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport')
    for (let n = 0; n < 9; n++) m.advance(1 / 120)
    const x = m.motor.x, v = m.motor.v
    m.select('forest')
    expect(m.motor.x).toBe(x); expect(m.motor.v).toBe(v)
    finish(m); expect(m.visible).toBe('forest')
  })
  it('can return to the still visible outfit and replay the same outfit', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport'); m.advance(1 / 60); m.select('shirt')
    finish(m); expect(m.visible).toBe('shirt')
    m.select('shirt', true); expect(m.turning).toBe(true)
    finish(m); expect(m.visible).toBe('shirt')
  })
  it('accepts a new outfit after the back swap and still settles correctly', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport')
    while (m.visible === 'shirt') m.advance(1 / 120)
    for (let n = 0; n < 22; n++) m.advance(1 / 120)
    m.select('evening'); finish(m); expect(m.visible).toBe('evening')
  })
  it('reduced motion settles immediately; pointer motion does not turn outfits', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport'); m.advance(1 / 60); m.settle()
    expect(m.visible).toBe('sport'); expect(m.turning).toBe(false); expect(m.motor.v).toBe(0)
    m.pointer(.5, -.5); finish(m)
    expect(m.visible).toBe('sport'); expect(wardrobeAngle(m.motor.x)).toBe(4)
  })
  it('bounds large frame gaps without destabilising the motor', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport')
    for (let n = 0; n < 120; n++) m.advance(n % 2 ? 1 / 240 : 10)
    finish(m); expect(m.visible).toBe('sport'); expect(Number.isFinite(m.motor.x)).toBe(true)
  })
  it('plays the entire fusion at half speed, including the camera and prop arrivals', () => {
    const half = new WardrobeMotion('shirt'), normal = new WardrobeMotion('shirt', 1)
    half.select('sport'); normal.select('sport')
    for (let n = 0; n < 100; n++) {
      half.advance(1 / 60); normal.advance(1 / 120)
      expect(half.frame(400, false)).toEqual(normal.frame(400, false))
      expect(half.visible).toBe(normal.visible)
    }
    expect(half.playbackRate).toBe(.5)
  })
  it('retreats the camera and releases the two props in order before sleeping', () => {
    const m = new WardrobeMotion('shirt'); m.select('sport')
    let retreat = 0, staggered = false
    for (let n = 0; n < 480; n++) {
      const moving = m.advance(1 / 120)
      retreat = Math.max(retreat, m.dolly.x)
      if (m.upperArrival.to === 0 && m.lowerArrival.to === 1) staggered = true
      if (!moving) break
    }
    expect(retreat).toBeGreaterThan(20); expect(staggered).toBe(true)
    expect([m.dolly.x, m.upperArrival.x, m.lowerArrival.x]).toEqual([0, 0, 0])
    expect(m.advance(1 / 60)).toBe(false)
  })
  it('keeps the chosen view through switching, replay and reduced motion', () => {
    const m = new WardrobeMotion('shirt'); m.setView('side'); m.intensity = 'lively'
    m.select('sport'); finish(m)
    expect(m.panX.x).toBe(-16); expect(m.panY.x).toBe(3)
    m.select('sport', true); finish(m)
    m.settle('forest')
    expect(m.view).toBe('side'); expect(m.panX.x).toBe(-16)
    expect(m.intensity).toBe('lively'); expect(m.dolly.x).toBe(0)
  })
  it('keeps breathing bounded with independent props, and emits a static frame for reduced motion', () => {
    const m = new WardrobeMotion('shirt'), samples = []
    for (let n = 0; n < 240; n++) { m.advance(1 / 30); samples.push(m.frame(800)) }
    expect(Math.max(...samples.map(f => f.person.breath))).toBeGreaterThan(1.9)
    expect(Math.min(...samples.map(f => f.person.breath))).toBeLessThan(-1.9)
    expect(samples.every(f => Math.abs(f.person.breath) <= 2.08 && Math.abs(f.person.sway) <= .88)).toBe(true)
    expect(samples.some(f => Math.abs(f.upper.y - f.lower.y) > 1)).toBe(true)
    expect(m.frame(800, false).person.breath).toBeCloseTo(0)
    expect(m.frame(800, false).person.sway).toBeCloseTo(0)
    expect(m.visible).toBe('shirt'); expect(m.turning).toBe(false)
  })
  it('reverses drawer travel without snapping the stage or restarting outfit motion', () => {
    const m = new WardrobeMotion('shirt'); m.setDrawer(false)
    for (let i = 0; i < 8; i++) m.advance(1 / 60)
    const x = m.drawer.x, velocity = m.drawer.v
    expect(x).toBeGreaterThan(0); expect(x).toBeLessThan(1)
    m.setDrawer(true); expect(m.drawer.x).toBe(x); expect(m.drawer.v).toBe(velocity)
    finish(m); expect(m.drawer.x).toBe(1); expect(m.visible).toBe('shirt')
    m.setDrawer(false, true); expect(m.frame(800).drawer).toBe(0)
  })
})
