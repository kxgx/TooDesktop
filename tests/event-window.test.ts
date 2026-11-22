import { describe, it, expect } from 'vitest'
import { createAction, actionSpan } from '../packages/events/animation.ts'
import { windowPreview } from '../packages/events/window-preview.ts'
import { actionSchema, windowTimelineIssues, type WindowAction } from '../packages/contracts/index.ts'
import { sequenceIssues, timelineRows } from '../packages/events/editing.ts'

const action = (kind: WindowAction['kind'], at: number, patch: Partial<WindowAction> = {}) => ({ ...createAction(kind, at), ...patch }) as WindowAction
describe('event-owned Explorer window', () => {
  it('rejects missing open, repeated open and operations after close', () => {
    expect(windowTimelineIssues([action('window-move', 1000)])).toHaveLength(1)
    expect(windowTimelineIssues([action('window-open', 0), action('window-open', 1000)])).toHaveLength(1)
    expect(windowTimelineIssues([action('window-open', 0), action('window-close', 1000), action('window-restore', 2000)])).toHaveLength(1)
    expect(windowTimelineIssues([action('window-open', 0), action('window-move', 1000), action('window-close', 3000)])).toEqual([])
    expect(actionSchema.safeParse(action('window-open', 0, { bounds: { x: .9, y: 0, width: .5, height: .5 } })).success).toBe(false)
  })
  it('scrubs deterministically, starts overlapping movement from the current position and restores size', () => {
    const open = action('window-open', 0)
    const move = action('window-move', 1000, { easing: 'linear', bounds: { x: 0, y: 0, width: .4, height: .4 } })
    const next = action('window-move', 1500, { easing: 'linear', bounds: { x: .4, y: .3, width: .5, height: .5 } })
    const actions = [open, move, next, action('window-maximize', 3000), action('window-restore', 4000), action('window-minimize', 5000), action('window-restore', 6000), action('window-close', 7000)]
    expect(windowPreview(actions, 1500).bounds.x).toBeCloseTo(.1)
    expect(windowPreview(actions, 2000).bounds.x).toBeCloseTo(.25)
    expect(windowPreview(actions, 3500).bounds.width).toBe(1)
    expect(windowPreview(actions, 4500).bounds.width).toBe(.5)
    expect(windowPreview(actions, 5500).visible).toBe(false)
    expect(windowPreview(actions, 6500).visible).toBe(true)
    expect(windowPreview(actions, 7500).visible).toBe(false)
    expect(windowPreview(actions, 1500).bounds.x).toBeCloseTo(.1)
    expect(windowPreview(actions, -1).visible).toBe(false)
    expect(actionSpan(move)).toBe(1000)
    expect(timelineRows(actions).filter(row => row.group === 'this-pc' && row.actions.some(a => a.kind === 'window-move'))).toHaveLength(2)
  })
})
