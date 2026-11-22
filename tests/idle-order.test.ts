import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import { nextIdleIndex } from '../packages/core/idle-order.ts'

// R045: 图零零's two idle loops (normal and sleeping) play in random order; sleeping still plays the sleep loop.
describe('idle order', () => {
  test('random, but never the same loop three times in a row', () => {
    const always = (x: number) => () => x
    expect(nextIdleIndex(2, 0, 1, always(0.1))).toEqual({ index: 0, streak: 2 })     // a second time is fine
    expect(nextIdleIndex(2, 0, 2, always(0.1))).toEqual({ index: 1, streak: 1 })     // a third is not
    expect(nextIdleIndex(2, 0, 2, always(0.9))).toEqual({ index: 1, streak: 1 })
    expect(nextIdleIndex(3, 2, 2, always(0.99))).toEqual({ index: 1, streak: 1 })   // one of the other two
    expect(nextIdleIndex(1, 0, 5)).toEqual({ index: 0, streak: 6 })                  // one loop: it just repeats
    let at = { index: 0, streak: 1 }, run = 1, seen = new Set<number>()
    for (let i = 0; i < 2000; i++) { const next = nextIdleIndex(2, at.index, at.streak); run = next.index === at.index ? run + 1 : 1; expect(run).toBeLessThanOrEqual(2); seen.add(next.index); at = next }
    expect([...seen].sort()).toEqual([0, 1])
  })

  test('the bundled catalog: the normal and the sleeping loop are both idle, sleeping plays the sleep loop', () => {
    const catalog = JSON.parse(readFileSync(join(import.meta.dirname, '../resources/tuling-chat/clips.json'), 'utf8'))
    expect(catalog.idle.map((c: { file: string }) => c.file)).toEqual(['tuling-idle-normal.mp4', 'tuling-idle-sleep.mp4'])
    expect(catalog.sleep.file).toBe('tuling-idle-sleep.mp4')
    // The normal loop's ends do not match: the next clip cross-fades in over its last 0.6 s; the sleep loop joins by itself.
    expect(catalog.idle.find((c: { file: string }) => c.file === 'tuling-idle-normal.mp4').fade).toBe(0.6)
    expect(catalog.idle.find((c: { file: string }) => c.file === 'tuling-idle-sleep.mp4').fade).toBeUndefined()
    expect(new Set(catalog.idle.map((c: { id: string }) => c.id)).size).toBe(2)
    const names = JSON.stringify(catalog)
    for (const gone of ['idle-0-178141ec', 'idle-1-63980682', 'idle-ff3a5d68']) expect(names).not.toContain(gone)
  })
})
