import { expect, it } from 'vitest'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { createAction, createIconScenePlayer, selectedIcons } from '../packages/events/animation.ts'
import { desktopRegion, resolveRegionAction } from '../packages/events/coordinates.ts'
import { compileField, fieldWeight } from '../packages/events/force-fields.ts'
import { repairBuiltinCoordinates } from '../packages/events/builtin-coordinates.ts'
import { draftSchema, type DesktopLayout, type FallAction, type ForceFieldAction } from '../packages/contracts/index.ts'
import { Store } from '../packages/core/store.ts'

const layouts: DesktopLayout[] = [
  { x: 0, y: 0, width: 1920, height: 1080 },
  { x: -1920, y: 0, width: 3840, height: 1080 },
  { x: 0, y: -1440, width: 5560, height: 3600 },
  { x: 0, y: -1137, width: 4000, height: 2577 }
].map((bounds, i) => {
  const primary = { x: 0, y: 0, width: i === 2 ? 3840 : i === 3 ? 2560 : 1920, height: i === 2 ? 2160 : i === 3 ? 1440 : 1080 }
  return { bounds, primary, displays: [{ bounds: primary, workArea: primary, primary: true }], iconsVisible: true,
    icons: [.1, .8].map((x, index) => ({ id: String(index), name: String(index), x: primary.x - bounds.x + primary.width * x, y: primary.y - bounds.y + 100, width: 32, height: 32, imageSize: 32, image: '' })) }
})
it('primary regions hit the same side with single, left secondary, vertical and 4K layouts', () => {
  const action = { ...createAction('icons-fall', 0), coordinateSpace: 'primary', region: { x: 0, y: 0, width: .3, height: 1 }, staggerMs: 0 } as FallAction
  for (const desktop of layouts) {
    expect(selectedIcons(action, desktop).map(i => i.id)).toEqual(['0'])
    const transformed = resolveRegionAction(action, desktop)
    expect(selectedIcons(transformed, desktop)).toEqual(selectedIcons(action, desktop))
    const a = createIconScenePlayer([action], desktop).evaluate(300), b = createIconScenePlayer([transformed], desktop).evaluate(300)
    expect(a).toEqual(b)
    expect(a.icons[0].y).not.toBe(0); expect(a.icons[1].y).toBeCloseTo(0, 8)
    const field = { ...createAction('force-field', 0), coordinateSpace: 'primary', region: action.region } as ForceFieldAction
    const f = compileField(field, desktop)
    expect(fieldWeight(f, desktop.icons[0].x + 16, desktop.icons[0].y + 16)).toBeGreaterThan(0)
    expect(fieldWeight(f, desktop.icons[1].x + 16, desktop.icons[1].y + 16)).toBe(0)
  }
  expect(desktopRegion({ ...action, coordinateSpace: undefined }, layouts[1])).toBe(action.region)
})

const wipe = draftSchema.parse({ id: '8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3', name: '擦擦', assetId: null, durationMs: 15084, muted: true, fit: 'cover', actions: [{ ...createAction('force-field', 4734), durationMs: 1000, region: { x: .5, y: 0, width: .5, height: 1 }, forceType: 'repel', strength: 4 }] })
it('repairs only exact approved old actions and keeps an atomic recovery copy of saved versions', () => {
  const fixed = repairBuiltinCoordinates(wipe)
  expect(fixed.actions[0]).toMatchObject({ coordinateSpace: 'primary', region: { x: 0, y: 0, width: 1, height: 1 } })
  expect(repairBuiltinCoordinates(fixed)).toBe(fixed)
  const changed = structuredClone(wipe); (changed.actions[0] as ForceFieldAction).region.x = .6; (changed.actions[0] as ForceFieldAction).region.width = .4
  expect(repairBuiltinCoordinates(changed)).toBe(changed)
  const user = { ...wipe, id: crypto.randomUUID() }; expect(repairBuiltinCoordinates(user)).toBe(user)
  const root = mkdtempSync(join(tmpdir(), 'too-coordinates-')), store = new Store(root)
  try {
    store.saveDraft(wipe)
    const db = new DatabaseSync(join(root, 'too-desktop.sqlite'))
    db.prepare('INSERT INTO revisions VALUES (?,?,?,?,?)').run(crypto.randomUUID(), wipe.id, 1, JSON.stringify(wipe), new Date().toISOString())
    store.migrateEventCoordinates(repairBuiltinCoordinates)
    expect(store.drafts()[0].spec).toEqual(fixed); expect(store.published()[0].spec).toEqual(fixed)
    const backup = JSON.parse((db.prepare('SELECT value FROM meta WHERE key=?').get('builtin-primary-coordinates:v1') as { value: string }).value)
    expect(backup.drafts[0].spec).toEqual(wipe); expect(backup.revisions[0].spec).toEqual(wipe)
    store.saveDraft(changed); store.migrateEventCoordinates(repairBuiltinCoordinates)
    expect(store.drafts()[0].spec).toEqual(changed); db.close()
  } finally { store.close(); rmSync(root, { recursive: true, force: true }) }
})
