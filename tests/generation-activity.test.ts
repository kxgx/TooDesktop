import { describe, expect, it } from 'vitest'
import { GenerationActivityWatch } from '../packages/generation/activity-watch.ts'

describe('generation inactivity reminders', () => {
  it('allows long opaque steps and never treats repeated status text as calculation activity', () => {
    let now = 0; const watch = new GenerationActivityWatch('job', () => now)
    watch.observe('采样', '0/20')
    now = 180_000; watch.observe('采样', '0/20'); expect(watch.check()).toBe(false)
    now = 599_999; expect(watch.check()).toBe(false)
    now++; expect(watch.check()).toBe(true)
    expect(watch.attention?.lastActivityAt).toBe(new Date(0).toISOString())
    expect(watch.check()).toBe(false)
  })
  it('uses real inner-layer activity while the displayed percentage stays unchanged', () => {
    let now = 0; const watch = new GenerationActivityWatch('job', () => now)
    watch.observe('采样', '0/20', true)
    for (let i = 0; i < 20; i++) { now += 60_000; watch.observe('采样', '0/20', true); expect(watch.check()).toBe(false) }
    now += 180_000; expect(watch.check()).toBe(true)
    expect(watch.observe('采样', '0/20', true)).toBe(true)
    expect(watch.attention).toBeUndefined()
  })
  it('snoozes a specific warning without changing true activity or dismissing a later warning', () => {
    let now = 600_000; const watch = new GenerationActivityWatch('job', () => now)
    now += 600_000; watch.check(); const first = watch.attention!
    expect(watch.continueWaiting('stale')).toBe(false)
    expect(watch.continueWaiting(first.detectedAt)).toBe(true)
    now += 599_999; expect(watch.check()).toBe(false)
    now++; expect(watch.check()).toBe(true)
    expect(watch.attention?.lastActivityAt).toBe(first.lastActivityAt)
    expect(watch.continueWaiting(first.detectedAt)).toBe(false)
  })
  it('returns to a conservative threshold after moving from detailed sampling into opaque decoding', () => {
    let now = 0; const watch = new GenerationActivityWatch('job', () => now)
    watch.observe('采样', '1/20', true)
    now = 1000; watch.observe('解码视频', 'decode')
    now += 180_000; expect(watch.check()).toBe(false)
    now += 420_000; expect(watch.check()).toBe(true)
  })
  it('keeps connection uncertainty separate from computation activity and respects acknowledgement', () => {
    let now = 0; const watch = new GenerationActivityWatch('job', () => now)
    expect(watch.connection(true)).toBe(true)
    const warning = watch.attention!
    expect(warning.reason).toBe('status-unavailable')
    watch.continueWaiting(warning.detectedAt)
    now = 1000; watch.observe('采样', '1/20', true)
    expect(watch.connection(true)).toBe(false)
    now = 600_000; expect(watch.check()).toBe(true)
    expect(watch.connection(false)).toBe(true)
    expect(watch.attention).toBeUndefined()
  })
})
