import { afterEach, describe, expect, test, vi } from 'vitest'
import { readdirSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { markTourSeen, placeBubble, resetTours, seenTours, tours } from '../apps/desktop/renderer/src/tour-steps.ts'

const root = resolve('apps/desktop/renderer/src')
const list = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap(e => e.isDirectory() ? list(join(dir, e.name)) : [join(dir, e.name)])
const sources = list(root).filter(p => p.endsWith('.tsx')).map(p => readFileSync(p, 'utf8')).join('\n')
const targetsOf = (s: (typeof tours)[number]['steps'][number]) => [s.target, ...(s.instead ? [s.instead.target] : [])].flat()
const selectors = tours.flatMap(t => [t.root, ...t.steps.flatMap(s => targetsOf(s).map(x => x.selector))])

describe('导览内容（R042）', () => {
  test('每页一小段：2–4 步，id 不重复', () => {
    expect(new Set(tours.map(t => t.id)).size).toBe(tours.length)
    for (const t of tours) expect(t.steps.length, t.id).toBeGreaterThanOrEqual(2)
    for (const t of tours) expect(t.steps.length, t.id).toBeLessThanOrEqual(4)
  })
  test('主页、聊天、创建角色、角色设置、我的壁纸、演出工作室、AI 创作、设置各有一段', () => {
    expect(tours.map(t => t.id).sort()).toEqual(['character-settings', 'chat', 'create-character', 'events', 'generation', 'home', 'settings', 'wallpapers'])
  })
  // 各页改版时 class 改了名，导览就会悄悄找不到东西：在这里拦住。
  test('锚点的 class 在界面源码里都还在', () => {
    const classes = [...new Set(selectors.flatMap(s => [...s.matchAll(/\.([\w-]+)/g)].map(m => m[1])))]
    const missing = classes.filter(c => !new RegExp(`["'\`\\s{]${c}["'\`\\s}]`).test(sources))
    expect(missing).toEqual([])
  })
  test('按文字找的分区按钮，文字在界面源码里', () => {
    const texts = tours.flatMap(t => t.steps.flatMap(s => targetsOf(s).map(x => x.text).filter((x): x is string => !!x)))
    for (const text of texts) expect(sources, text).toContain(`'${text}'`)
  })
  test('文字照 D011：一句大白话，称呼写 TA，不写她 / 他', () => {
    for (const t of tours) for (const say of t.steps.flatMap(s => [s.say, ...(s.instead ? [s.instead.say] : [])])) {
      expect(say, say).not.toMatch(/[她他]/)
      expect(say.length, say).toBeLessThanOrEqual(60)
    }
  })
  test('要亲手点的那一步只框一样东西', () => {
    for (const t of tours) for (const s of t.steps) if (s.act) expect(Array.isArray(s.target), s.say).toBe(false)
  })
})

describe('看过哪段记在本地', () => {
  afterEach(() => vi.unstubAllGlobals())
  function stubStorage(initial?: string) {
    const store = new Map<string, string>(initial === undefined ? [] : [['too-desktop.tours.v1', initial]])
    vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) })
    return store
  }
  test('记下、读回、重置', () => {
    stubStorage()
    expect(seenTours().size).toBe(0)
    markTourSeen('home'); markTourSeen('chat'); markTourSeen('home')
    expect([...seenTours()].sort()).toEqual(['chat', 'home'])
    resetTours()
    expect(seenTours().size).toBe(0)
  })
  test('存的东西坏了就当没看过，不报错', () => {
    stubStorage('{oops'); expect(seenTours().size).toBe(0)
    stubStorage('{"a":1}'); expect(seenTours().size).toBe(0)
    stubStorage('["home",3]'); expect([...seenTours()]).toEqual(['home'])
  })
  test('存不了（隐私模式之类）也不报错', () => {
    vi.stubGlobal('localStorage', { getItem: () => { throw Error('blocked') }, setItem: () => { throw Error('blocked') }, removeItem: () => { throw Error('blocked') } })
    expect(() => markTourSeen('home')).not.toThrow()
    expect(() => resetTours()).not.toThrow()
    expect(seenTours().size).toBe(0)
  })
})

describe('说明放在哪', () => {
  const bubble = { w: 300, h: 120 }, view = { w: 2560, h: 1400 }
  const overlaps = (f: { x0: number; y0: number; x1: number; y1: number }, p: { x: number; y: number }) => !(p.x + bubble.w <= f.x0 || p.x >= f.x1 || p.y + bubble.h <= f.y0 || p.y >= f.y1)
  const inside = (p: { x: number; y: number }, v = view) => p.x >= 0 && p.y >= 0 && p.x + bubble.w <= v.w && p.y + bubble.h <= v.h
  test('默认放在框下面，水平对着框', () => {
    const f = { x0: 1000, y0: 200, x1: 1200, y1: 250 }, p = placeBubble(f, bubble, view)
    expect(p.y).toBe(262); expect(p.x).toBe(950)
  })
  // 演出工作室第 2、3 步（实测坐标）：按钮在一列的右端，放下面会盖住下一行同样的按钮，所以放左边。
  test('side: left 放在框左边，和框同一行，不压框', () => {
    const f = { x0: 2360, y0: 229, x1: 2534, y1: 287 }, p = placeBubble(f, bubble, view, 'left')
    expect(p.x + bubble.w).toBeLessThanOrEqual(f.x0)
    expect(p.y).toBeLessThan(f.y1); expect(p.y + bubble.h).toBeGreaterThan(f.y0)
    expect(overlaps(f, p)).toBe(false); expect(inside(p)).toBe(true)
  })
  test('左边放不下时 side: left 照常放下面', () => {
    const f = { x0: 20, y0: 100, x1: 120, y1: 140 }, p = placeBubble(f, bubble, view, 'left')
    expect(p.y).toBe(152); expect(overlaps(f, p)).toBe(false)
  })
  test('框贴着窗口底：放上面；上下都不够：放右边，再不行放左边', () => {
    expect(placeBubble({ x0: 500, y0: 1300, x1: 700, y1: 1390 }, bubble, view).y).toBe(1300 - 12 - 120)
    const tall = { x0: 200, y0: 20, x1: 400, y1: 1380 }
    const r = placeBubble(tall, bubble, view); expect(r.x).toBe(412); expect(overlaps(tall, r)).toBe(false)
    const rightEdge = { x0: 2000, y0: 20, x1: 2550, y1: 1380 }
    const l = placeBubble(rightEdge, bubble, view); expect(l.x + bubble.w).toBeLessThanOrEqual(2000); expect(overlaps(rightEdge, l)).toBe(false)
  })
  test('框几乎占满窗口：放在框里的下沿，不出窗口', () => {
    const small = { w: 1060, h: 720 }, p = placeBubble({ x0: 0, y0: 0, x1: 1060, y1: 720 }, bubble, small)
    expect(inside(p, small)).toBe(true); expect(p.y).toBe(720 - 120 - 24)
  })
})
