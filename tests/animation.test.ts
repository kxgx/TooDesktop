import { describe, expect, it } from 'vitest'
import { desktopLayoutSchema, draftSchema, eventSpecSchema, type DesktopLayout, type FallAction } from '../packages/contracts/index.ts'
import { actionSpan, createAction, createIconScenePlayer, iconScene, motionPresets, selectedIcons } from '../packages/events/animation.ts'
import { fitNewAction, sequenceIssues, starterActions, timelineRows } from '../packages/events/editing.ts'

const desktop: DesktopLayout = { bounds: { x: 0, y: -1000, width: 2000, height: 2000 }, primary: { x: 0, y: 0, width: 1000, height: 1000 }, displays: [
  { bounds: { x: 0, y: 0, width: 1000, height: 1000 }, workArea: { x: 0, y: 0, width: 1000, height: 960 }, primary: true },
  { bounds: { x: 1000, y: -1000, width: 1000, height: 1000 }, workArea: { x: 1000, y: -1000, width: 1000, height: 1000 }, primary: false }
], iconsVisible: true, icons: [
  { id: 'b', name: 'Second', x: 110, y: 1100, width: 80, height: 90, imageSize: 48, image: 'data:image/png;base64,' },
  { id: 'a', name: 'First', x: 10, y: 1050, width: 80, height: 90, imageSize: 48, image: 'data:image/png;base64,' },
  { id: 'c', name: 'Outside', x: 1700, y: 100, width: 80, height: 90, imageSize: 48, image: 'data:image/png;base64,' }
] }
function fall(): FallAction { return { ...createAction('icons-fall', 500) as FallAction, region: { x: 0, y: 0.5, width: 0.5, height: 0.5 }, durationMs: 1000, staggerMs: 200, order: 'left-to-right' } }
describe('shared animation used by preview and desktop', () => {
  it('selects a normalized virtual-screen region and orders its real icons', () => {
    const action = fall()
    expect(selectedIcons(action, desktop).map(i => i.id)).toEqual(['a', 'b'])
    expect(selectedIcons({ ...action, order: 'right-to-left' }, desktop).map(i => i.id)).toEqual(['b', 'a'])
    expect(actionSpan(action, desktop)).toBe(1200)
  })
  it('staggers movement, preserves unselected icons, and resets on show-icons', () => {
    const action = fall(), before = iconScene([action], desktop, 400)
    expect(before.compositing).toBe(false)
    const mid = iconScene([action], desktop, 600)
    expect(mid.icons.find(i => i.id === 'a')!.y).toBeGreaterThan(0)
    expect(mid.icons.find(i => i.id === 'b')!.y).toBe(0)
    expect(iconScene([action], desktop, 1800).icons.map(i => i.opacity)).toEqual([0, 0, 1])
    expect(iconScene([action, createAction('show-icons', 1900)], desktop, 2000).icons.map(i => i.opacity)).toEqual([1, 1, 1])
    expect(iconScene([action, createAction('hide-icons', 550)], desktop, 600).icons.every(i => i.opacity === 0)).toBe(true)
  })
  it('can leave icons resting and piled above each display work-area floor', () => {
    const action = { ...fall(), settleAtBottom: true }
    const landed = iconScene([action], desktop, 8000), again = iconScene([action], desktop, 9000)
    expect(landed).toEqual(again)
    expect(landed.icons.map(i => i.opacity)).toEqual([1, 1, 1])
    const first = landed.icons.find(i => i.id === 'a')!, source = desktop.icons.find(i => i.id === 'a')!
    const angle=first.rotation*Math.PI/180, bottom=source.y+first.y+source.height/2+Math.abs(Math.sin(angle))*source.width/2+Math.abs(Math.cos(angle))*source.height/2
    expect(bottom).toBeCloseTo(1960,0)
    expect(first.rotation).not.toBe(0)
    expect(iconScene([action, createAction('show-icons', 1900)], desktop, 2000).icons.every(i => i.x === 0 && i.y === 0 && i.opacity === 1)).toBe(true)
  })

  it('keeps the incremental scene player deterministic while advancing and seeking', () => {
    const action = { ...fall(), settleAtBottom: true, staggerMs: 0 }, player = createIconScenePlayer([action], desktop)
    const check = (time: number) => {
      const expected = iconScene([action], desktop, time), actual = player.evaluate(time)
      expect(actual.compositing).toBe(expected.compositing)
      for (let index = 0; index < expected.icons.length; index++) {
        for (const key of ['x', 'y', 'rotation', 'scale', 'opacity'] as const) expect(actual.icons[index][key]).toBeCloseTo(expected.icons[index][key], 7)
      }
    }
    for (const time of [0, 250, 900, 1700, 5000, 9000, 900]) check(time)
  })
  it('is seekable and deterministic, with distinct styles and reversible window actions', () => {
    const action = fall(), first = iconScene([action], desktop, 900)
    iconScene([action], desktop, 1700)
    expect(iconScene([action], desktop, 900)).toEqual(first)
    expect(iconScene([{ ...action, style: 'tumble' }], desktop, 900).icons).not.toEqual(first.icons)
    const windows = [createAction('show-desktop', 0), createAction('restore-windows', 1000)]
    expect(iconScene(windows, desktop, 500).desktopShown).toBe(true)
    expect(iconScene(windows, desktop, 1100).desktopShown).toBe(false)
    expect(iconScene([action], { ...desktop, iconsVisible: false }, 900).icons.every(i => i.opacity === 0)).toBe(true)
  })
  it('launches an explosion away from the selection center and applies adjustable gravity', () => {
    const action = { ...fall(), atMs: 0, region: { x: 0, y: 0, width: 1, height: 1 }, durationMs: 2000, staggerMs: 0, motion: structuredClone(motionPresets.explode.motion) }
    const burst = iconScene([action], desktop, 250)
    expect(burst.icons.find(icon => icon.id === 'a')!.x).toBeLessThan(0)
    expect(burst.icons.find(icon => icon.id === 'c')!.x).toBeGreaterThan(0)
    expect(iconScene([action], desktop, 250)).toEqual(burst)
    const neutral = { ...action, motion: { ...action.motion, preset: 'custom' as const, emitter: 'directional' as const, speed: 0, spreadDeg: 0, gravity: 0 } }
    const heavy = { ...neutral, motion: { ...neutral.motion, gravity: 4 } }
    expect(iconScene([heavy], desktop, 500).icons.find(icon => icon.id === 'a')!.y).toBeGreaterThan(iconScene([neutral], desktop, 500).icons.find(icon => icon.id === 'a')!.y)
  })
  it('keeps physical velocity across the editable time-window endpoint', () => {
    const action = { ...fall(), atMs: 0, durationMs: 10000, staggerMs: 0, style: 'tumble' as const, settleAtBottom: true, motion: { preset: 'custom' as const, emitter: 'directional' as const, speed: .05, angleDeg: -90, spreadDeg: 0, gravity: 0, drag: 0, spin: .4, restitution: .2 } }
    const isolated = { ...desktop, icons: [{ ...desktop.icons.find(i => i.id === 'a')!, x: 400 }] }
    const positions = [9600, 10600, 11600].map(time => iconScene([action], isolated, time).icons.find(icon => icon.id === 'a')!)
    expect(positions[1].y - positions[0].y).toBeCloseTo(positions[2].y - positions[1].y, 8)
    expect(positions[1].rotation - positions[0].rotation).toBeCloseTo(positions[2].rotation - positions[1].rotation, 8)
    expect(positions[1].y).toBeLessThan(positions[0].y)
    const exiting = { ...action, durationMs: 1000, settleAtBottom: false, motion: { ...action.motion, angleDeg: 0, spin: 0 } }
    const before = iconScene([exiting], desktop, 900).icons.find(icon => icon.id === 'a')!
    const after = iconScene([exiting], desktop, 1100).icons.find(icon => icon.id === 'a')!
    expect(after.opacity).toBe(1)
    expect(after.x).toBeGreaterThan(before.x)
  })
  it('keeps legacy actions on their published time-based endpoint', () => {
    const action = { ...fall(), motion: structuredClone(motionPresets.legacy.motion) }
    expect(iconScene([action], desktop, action.atMs + action.durationMs - 1).icons.find(icon => icon.id === 'a')!.opacity).toBeGreaterThan(0)
    expect(iconScene([action], desktop, action.atMs + action.durationMs).icons.find(icon => icon.id === 'a')!.opacity).toBe(0)
  })
  it('does not respawn icons that an earlier action already moved out of the desktop', () => {
    const first = { ...fall(), atMs: 0, durationMs: 300, staggerMs: 0, region: { x: 0, y: 0, width: 1, height: 1 }, motion: structuredClone(motionPresets.legacy.motion) }
    const second = { ...first, id: crypto.randomUUID(), atMs: 700, direction: 'left' as const }
    const result = iconScene([first, second], desktop, 1300)
    expect(result.icons.every(icon => icon.opacity === 0)).toBe(true)
  })
  it('lets a later region affect an icon at its current in-flight position', () => {
    const first = { ...fall(), atMs: 0, durationMs: 3000, staggerMs: 0, region: { x: 0, y: .5, width: .05, height: .1 }, motion: { preset: 'custom' as const, emitter: 'directional' as const, speed: .5, angleDeg: 0, spreadDeg: 0, gravity: 0, drag: 0, spin: 0, restitution: 0 } }
    const second = { ...fall(), id: crypto.randomUUID(), atMs: 500, durationMs: 400, staggerMs: 0, region: { x: .1, y: .5, width: .1, height: .1 }, motion: structuredClone(motionPresets.legacy.motion) }
    const isolated = { ...desktop, icons: [desktop.icons.find(i => i.id === 'a')!] }
    expect(iconScene([first], isolated, 1000).icons.find(icon => icon.id === 'a')!.opacity).toBe(1)
    expect(iconScene([first, second], isolated, 1000).icons.find(icon => icon.id === 'a')!.opacity).toBe(0)
  })
  it('can apply a later effect to an icon resting at the bottom', () => {
    const first = { ...fall(), atMs: 0, durationMs: 700, staggerMs: 0, settleAtBottom: true }
    const second = { ...fall(), id: crypto.randomUUID(), atMs: 8000, durationMs: 400, staggerMs: 0, region: { x: 0, y: .9, width: .5, height: .1 }, direction: 'right' as const, motion: structuredClone(motionPresets.legacy.motion) }
    expect(iconScene([first], desktop, 9000).icons.find(icon => icon.id === 'a')!.opacity).toBe(1)
    expect(iconScene([first, second], desktop, 9000).icons.find(icon => icon.id === 'a')!.opacity).toBe(0)
  })
  it('retains old actions, rejects invalid regions/parameters, and validates publish duration', () => {
    const draft = { id: crypto.randomUUID(), assetId: crypto.randomUUID(), name: 'timeline', durationMs: 3000, actions: [createAction('hide-icons', 0), fall()], fit: 'cover', muted: true }
    expect(eventSpecSchema.safeParse(draft).success).toBe(true)
    const { settleAtBottom: _oldField, motion: _oldMotion, ...legacyFall } = fall()
    const parsedLegacy = draftSchema.parse({ ...draft, actions: [legacyFall] })
    expect(parsedLegacy.actions[0]).toMatchObject({ kind: 'icons-fall', settleAtBottom: false, motion: { preset: 'legacy' } })
    expect(draftSchema.safeParse({ ...draft, actions: [{ ...fall(), region: { x: 0.9, y: 0, width: 0.5, height: 1 } }] }).success).toBe(false)
    expect(draftSchema.safeParse({ ...draft, actions: [{ ...fall(), staggerMs: -1 }] }).success).toBe(false)
    expect(draftSchema.safeParse({ ...draft, actions: [{ ...fall(), motion: { ...fall().motion, speed: 3.1 } }] }).success).toBe(false)
    expect(eventSpecSchema.safeParse({ ...draft, durationMs: 1000 }).success).toBe(false)
    expect(desktopLayoutSchema.safeParse(desktop).success).toBe(true)
  })
})
describe('editor timing and guidance', () => {
  it('allocates overlapping actions of the same type to separate timeline lanes', () => {
    const first = { ...fall(), atMs: 500, durationMs: 1200, staggerMs: 0 }, second = { ...fall(), id: crypto.randomUUID(), atMs: 700, durationMs: 600, staggerMs: 0 }, third = { ...fall(), id: crypto.randomUUID(), atMs: 2000, durationMs: 500, staggerMs: 0 }
    const animationRows = timelineRows([first, second, third], desktop).filter(row => row.group === 'animation')
    expect(animationRows).toHaveLength(2)
    expect(animationRows[0].actions.map(action => action.id)).toEqual([first.id, third.id])
    expect(animationRows[1].actions.map(action => action.id)).toEqual([second.id])
  })
  it('fits the whole cascade near the end and keeps starter sequences within short and long videos', () => {
    for (const durationMs of [500, 1000, 6000, 30000]) {
      expect(() => fitNewAction('icons-fall', durationMs - 1, durationMs, desktop)).toThrow('没有足够时间')
      const action = fitNewAction('icons-fall', durationMs - 250, durationMs, desktop)
      expect(action.atMs).toBe(durationMs - 250)
      expect(action.atMs + actionSpan(action, desktop)).toBeLessThanOrEqual(durationMs)
      const actions = starterActions(durationMs, desktop)
      const draft = { id: crypto.randomUUID(), assetId: crypto.randomUUID(), name: 'starter', durationMs, actions, fit: 'cover' as const, muted: true }
      expect(eventSpecSchema.safeParse(draft).success).toBe(true)
      expect(sequenceIssues(draft, desktop)).toEqual([])
      expect(iconScene(actions, desktop, durationMs - 1).icons.every(i => i.opacity === 1)).toBe(true)
    }
  })
  it('explains invisible animations and accepts an explicit visibility repair', () => {
    const draft = { id: crypto.randomUUID(), assetId: crypto.randomUUID(), name: 'hidden', durationMs: 5000, actions: [createAction('hide-icons', 0), fall()], fit: 'cover' as const, muted: true }
    expect(sequenceIssues(draft, desktop).some(s => s.includes('已隐藏'))).toBe(true)
    expect(sequenceIssues({ ...draft, actions: [draft.actions[0], createAction('show-icons', 100), fall()] }, desktop)).toEqual([])
    expect(sequenceIssues({ ...draft, actions: [{ ...fall(), region: { x: .6, y: .6, width: .1, height: .1 } }] }, desktop)).toEqual([])
  })
})
