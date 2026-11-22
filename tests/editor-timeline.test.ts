import { expect, it } from 'vitest'
import { draftSchema, type DesktopLayout, type EventDraft, type FallAction } from '../packages/contracts/index.ts'
import { createAction, motionPresets } from '../packages/events/animation.ts'
import { actionCandidates, normalizeTimeline, placeAction, snapTime } from '../packages/events/timeline.ts'
const draft = (actions: EventDraft['actions']): EventDraft => ({ id: crypto.randomUUID(), assetId: null, name: 'test', durationMs: 6000, actions, fit: 'cover', muted: true })
it('migrates old drafts once, persists track identities and preserves same-time script order', () => {
  const a = createAction('icons-fall', 0), b = createAction('icons-fall', 0), c = createAction('show-icons', 0)
  const migrated = normalizeTimeline(draft([a, b, c]))
  expect(migrated.actions[0].trackId).not.toBe(migrated.actions[1].trackId)
  const moved = { ...migrated, actions: migrated.actions.map((a, i) => i === 0 ? { ...a, atMs: 2000 } : a) }
  expect(normalizeTimeline(draftSchema.parse(moved)).actions.map(a => a.trackId)).toEqual(migrated.actions.map(a => a.trackId))
  const reorganized = placeAction(migrated, migrated.actions[0], undefined, undefined, true)
  expect(reorganized.actions.map(a => a.id)).toEqual([a.id, b.id, c.id])
  expect(reorganized.tracks).toHaveLength(migrated.tracks!.length + 1)
})
it('new actions do not reuse locked or occupied tracks', () => {
  let spec = normalizeTimeline(draft([createAction('window-open', 0)]))
  spec = { ...spec, tracks: spec.tracks!.map(t => ({ ...t, locked: true })) }
  const next = placeAction(spec, createAction('window-move', 2000))
  expect(next.tracks).toHaveLength(2)
  expect(next.actions[0].trackId).toBe(spec.actions[0].trackId)
  expect(next.actions[1].trackId).not.toBe(spec.actions[0].trackId)
})
it('snaps within a pixel-derived threshold without quantizing arbitrary times', () => {
  expect(snapTime(1993, [0, 2000, 6000], 8)).toEqual({ value: 2000, target: 2000 })
  expect(snapTime(1977, [0, 2000, 6000], 8)).toEqual({ value: 1977, target: undefined })
})
it('range candidate counts use moving and vanished entities at action time', () => {
  const desktop: DesktopLayout = { bounds: {x:0,y:0,width:1000,height:1000}, primary:{x:0,y:0,width:1000,height:1000}, displays:[],iconsVisible:true,icons:[{id:'one',name:'one',x:100,y:100,width:48,height:48,imageSize:48,image:''}] }
  const a = { ...createAction('icons-fall', 0), motion: structuredClone(motionPresets.drop.motion), staggerMs: 0 } as FallAction
  const b = { ...createAction('icons-fall', 300), region: {x:0,y:.15,width:1,height:.85} } as FallAction
  expect(actionCandidates([a,b], b, desktop)).toHaveLength(1)
  expect(actionCandidates([a,{...b,atMs:5000}], {...b,atMs:5000}, desktop)).toHaveLength(0)
  const show = createAction('show-icons', 5000)
  expect(actionCandidates([a,show,{...b,atMs:5000,region:{x:0,y:0,width:1,height:1}}], {...b,atMs:5000,region:{x:0,y:0,width:1,height:1}}, desktop)).toHaveLength(1)
})
