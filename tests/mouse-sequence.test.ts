import { describe, expect, it } from 'vitest'
import { draftSchema, eventSpecSchema, type DesktopLayout, type MouseAction } from '../packages/contracts/index.ts'
import { mouseSequenceIssues } from '../packages/contracts/mouse.ts'
import { createMouseSelection, dragStarts, hitSceneIcon, mouseFrame, retimeMouse } from '../packages/events/mouse.ts'
import { createAction, createIconScenePlayer } from '../packages/events/animation.ts'
import { normalizeTimeline } from '../packages/events/timeline.ts'
import { createMouseTool, insertMousePoint, mouseTools, moveMouseAnchor } from '../packages/events/mouse-editing.ts'

const clip = (): MouseAction => ({ id: crypto.randomUUID(), atMs: 100, kind: 'mouse-sequence', durationMs: 1000, points: [
  { ms: 0, x: .5, y: .5, buttons: 0 }, { ms: 100, x: .5, y: .5, buttons: 1 },
  { ms: 400, x: .7, y: .7, buttons: 3 }, { ms: 500, x: .8, y: .8, buttons: 2 }, { ms: 700, x: .9, y: .9, buttons: 0 }, { ms: 1000, x: .9, y: .9, buttons: 0 }
] })
const desktop: DesktopLayout = { bounds: { x: -1000, y: 0, width: 2000, height: 1000 }, primary: { x: 0, y: 0, width: 1000, height: 1000 }, displays: [], iconsVisible: true, icons: [{ id: 'a', name: 'A', x: 1200, y: 550, width: 90, height: 100, imageSize: 48, image: 'data:image/png;base64,' }] }

describe('recorded mouse gestures', () => {
  it('places balanced mouse presets on the primary screen of a virtual desktop', () => {
    for (const tool of mouseTools) {
      const a = createMouseTool(tool.id, 200, 200, desktop)
      expect(mouseSequenceIssues([a], 400)).toEqual([])
      expect(a.points.every(p => p.x >= .5 && p.x <= 1 && p.ms <= 200)).toBe(true)
      expect(a.points[0].buttons).toBe(0); expect(a.points.at(-1)!.buttons).toBe(0)
    }
    expect(() => createMouseTool('move', 0, 199, desktop)).toThrow()
  })
  it('moves all stationary click edges together without changing their timestamps or button states', () => {
    const a = createMouseTool('double', 0, 1000, desktop)
    const points = moveMouseAnchor(a.points, 0, { ...a.points[0], x: .7, y: .4 })
    expect(points.every(p => p.x === .7 && p.y === .4)).toBe(true)
    expect(points.map(({ ms, buttons }) => ({ ms, buttons }))).toEqual(a.points.map(({ ms, buttons }) => ({ ms, buttons })))
    expect(dragStarts(points, 2000, 1000)).toEqual([])
    const expanded = insertMousePoint(a, 1)
    expect(expanded[2].buttons).toBe(1)
    const edited = { ...a, points: expanded }
    expect(mouseSequenceIssues([edited], 1000)).toEqual([])
  })
  it('keeps independent button edges through retiming, including simultaneous events and backwards scrub', () => {
    const a = clip(), b = { ...a, ...retimeMouse(a, 200) }
    expect(b.points.map(p => p.buttons)).toEqual([0, 1, 3, 2, 0, 0])
    expect(mouseFrame(a, 550)?.buttons).toBe(3)
    expect(mouseFrame(a, 650)?.buttons).toBe(2)
    expect(mouseFrame(a, 250)?.buttons).toBe(1)
    expect(mouseFrame(a, 50)).toBeUndefined()
    expect(mouseFrame(a, 1150)).toBeUndefined()
    expect(mouseSequenceIssues([b], 1000)).toEqual([])
  })
  it('rejects unbalanced, unordered, oversize, out-of-range and simultaneous cursor streams before publication', () => {
    const a = clip(), spec = { id: crypto.randomUUID(), name: 'Mouse', assetId: crypto.randomUUID(), durationMs: 3000, actions: [a], fit: 'cover', muted: true }
    expect(eventSpecSchema.safeParse(spec).success).toBe(true)
    expect(eventSpecSchema.safeParse({ ...spec, actions: [a, { ...a, id: crypto.randomUUID(), trackId: 'another-track' }] }).success).toBe(false)
    expect(eventSpecSchema.safeParse({ ...spec, actions: [{ ...a, points: a.points.slice(0, -2) }] }).success).toBe(false)
    expect(eventSpecSchema.safeParse({ ...spec, actions: [{ ...a, points: [...a.points].reverse() }] }).success).toBe(false)
    expect(eventSpecSchema.safeParse({ ...spec, actions: [{ ...a, atMs: 2500 }] }).success).toBe(false)
    expect(draftSchema.safeParse({ ...spec, actions: [{ ...a, points: [{ ms: 0, x: 1.2, y: .5, buttons: 4 }, a.points[1]] }] }).success).toBe(false)
  })
  it('detects both drag origins, including movement on the release edge', () => {
    expect(dragStarts(clip().points, 1000, 1000)).toEqual([1, 2])
    expect(dragStarts([{ ms: 0, x: .1, y: .1, buttons: 0 }, { ms: 1, x: .1, y: .1, buttons: 1 }, { ms: 20, x: .2, y: .2, buttons: 0 }], 1000, 1000)).toEqual([1])
  })
  it('checks icon positions in the virtual desktop including label cells and displaced entities', () => {
    const poses = createIconScenePlayer([], desktop).evaluate(0).icons
    expect(hitSceneIcon({ x: .625, y: .64 }, desktop, poses)?.id).toBe('a')
    expect(hitSceneIcon({ x: .5, y: .5 }, desktop, poses)).toBeUndefined()
    poses[0].x = -400
    expect(hitSceneIcon({ x: .425, y: .6 }, desktop, poses)?.id).toBe('a')
    expect(hitSceneIcon({ x: .625, y: .6 }, desktop, poses)).toBeUndefined()
  })
  it('retains selection on virtual icons after release and uses a persistent mouse track', () => {
    const a = clip(), selection = createMouseSelection([a], desktop), poses = createIconScenePlayer([], desktop).evaluate(0).icons
    expect(selection(550, poses).rectangle).toBeDefined()
    expect([...selection(850, poses).ids]).toEqual(['a'])
    expect(selection(150, poses).ids.size).toBe(0)
    const draft = normalizeTimeline({ id: crypto.randomUUID(), name: '', assetId: null, durationMs: 3000, actions: [a, createAction('show-desktop', 0)], fit: 'cover', muted: true })
    expect(draft.tracks?.find(t => t.id === draft.actions[0].trackId)?.group).toBe('mouse')
    expect(normalizeTimeline(draft).tracks).toEqual(draft.tracks)
  })
})
