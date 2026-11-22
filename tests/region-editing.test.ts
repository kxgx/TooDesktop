import { describe, expect, it } from 'vitest'
import { regionSchema, type DesktopLayout } from '../packages/contracts/index.ts'
import { initialRegion, transformRegion, viewRegion } from '../packages/events/region-editing.ts'

describe('visible region editing', () => {
  it('maps a primary monitor after a negative-coordinate secondary monitor', () => {
    const bounds = { x: -1920, y: -200, width: 4480, height: 1640 }, primary = { x: 0, y: 0, width: 2560, height: 1440 }
    const region = viewRegion(bounds, primary)
    expect(region.x * bounds.width + bounds.x).toBeCloseTo(0)
    expect(region.y * bounds.height + bounds.y).toBeCloseTo(0)
    expect(region.width * bounds.width).toBe(2560)
    expect(regionSchema.safeParse(region).success).toBe(true)
  })
  it('creates a visible box containing an initial icon without replacing authored regions', () => {
    const layout: DesktopLayout = { bounds: { x: -1920, y: 0, width: 4480, height: 1440 }, primary: { x: 0, y: 0, width: 2560, height: 1440 }, displays: [], iconsVisible: true, icons: [{ id: 'first', name: 'first', x: 1940, y: 20, width: 70, height: 80, imageSize: 48, image: 'data:image/png;base64,' }] }
    const r = initialRegion(layout, layout.primary), x = 1975 / 4480, y = 60 / 1440
    expect(x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height).toBe(true)
    expect(r.width).toBeLessThan(2560 / 4480)
    expect(regionSchema.safeParse(r).success).toBe(true)
  })
  it('clamps a moved rectangle without changing its size', () => {
    expect(transformRegion({ x: .2, y: .3, width: .4, height: .5 }, 'move', 2, -2)).toEqual({ x: .6, y: 0, width: .4, height: .5 })
  })
  it('keeps all eight resize handles positive and inside the desktop when dragged past an edge', () => {
    const r = { x: .2, y: .3, width: .4, height: .5 }
    for (const handle of ['n', 's', 'e', 'w', 'nw', 'ne', 'sw', 'se'] as const) for (const delta of [-2, 2]) {
      const next = transformRegion(r, handle, delta, delta, .02, .02)
      expect(regionSchema.safeParse(next).success).toBe(true)
      expect(next.width).toBeGreaterThanOrEqual(.02 - 1e-9)
      expect(next.height).toBeGreaterThanOrEqual(.02 - 1e-9)
    }
  })
})
