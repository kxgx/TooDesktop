import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, test } from 'vitest'
import { CharacterMemory, SIMILAR, asksAboutPast, memoryPrompt, parseOps, parseTidy, recallMark, relatedEvents, searchPast, tidyPrompt, type Memory } from '../packages/core/character-memory.ts'
import { cosine } from '../packages/ai/embedding.ts'

// R040 phase three: the daily tidy-up, TA 眼中的你, old conversations and recall by meaning.
const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
const folder = () => { const d = mkdtempSync(join(tmpdir(), 'memory3-')); dirs.push(d); return d }
const memory = (kind: Memory['kind'], text: string, extra: Partial<Memory> = {}): Memory => ({ id: crypto.randomUUID(), kind, text, importance: 2, createdAt: '2026-11-01T12:00:00.000Z', updatedAt: '2026-11-01T12:00:00.000Z', ...extra })

describe('daily tidy-up', () => {
  test('merges and deletes without a chat note, keeps pinned ones, writes the relationship, once a day', () => {
    const m = new CharacterMemory(folder(), () => '2026-11-21')
    m.merge('tuling', [
      { kind: 'profile', text: '用户喜欢喝咖啡', importance: 2 }, { kind: 'profile', text: '用户每天早上要喝一杯咖啡', importance: 2 },
      { kind: 'profile', text: '用户是程序员', importance: 2 }, { kind: 'profile', text: '用户住在杭州', importance: 2 },
      { kind: 'event', text: '用户上周去爬山了', importance: 1 }, { kind: 'promise', text: '用户和TA约好周末看电影', importance: 2 },
    ])
    const pinned = m.list('tuling').find(x => x.text === '用户住在杭州')!; m.pin('tuling', pinned.id, true)
    const notesBefore = m.notes('tuling').length
    expect(m.needsTidy('tuling', '2026-11-21')).toBe(true)
    const known = m.list('tuling').map((memory, i) => ({ ref: 'm' + (i + 1), memory })), refs = new Map(known.map(k => [k.ref, k.memory.id]))
    const ref = (text: string) => known.find(k => k.memory.text === text)!.ref
    const raw = JSON.stringify({ ops: [
      { op: 'update', ref: ref('用户喜欢喝咖啡'), text: '用户喜欢咖啡，每天早上都要喝一杯' }, { op: 'delete', ref: ref('用户每天早上要喝一杯咖啡'), by: ref('用户喜欢喝咖啡') },
      { op: 'delete', ref: ref('用户住在杭州'), by: ref('用户是程序员') }, { op: 'add', kind: 'profile', text: '不该加的' },
      { op: 'delete', ref: ref('用户是程序员') }, { op: 'delete', ref: ref('用户上周去爬山了'), by: ref('用户喜欢喝咖啡') },
    ], relationship: '用户是个爱喝咖啡、经常熬夜的程序员，和TA相处很轻松。' })
    const t = parseTidy('<think>…</think>```json\n' + raw + '\n```')
    expect(t.ops.map(o => o.op)).toEqual(['update', 'delete', 'delete', 'delete', 'delete'])   // no additions from a tidy-up
    expect(m.tidy('tuling', t.ops, refs, t.relationship, '2026-11-21')).toBe(true)
    const texts = m.list('tuling').map(x => x.text)
    expect(texts).toContain('用户喜欢咖啡，每天早上都要喝一杯'); expect(texts).not.toContain('用户每天早上要喝一杯咖啡'); expect(texts).toContain('用户住在杭州')
    // deletes without a replacement, or replaced by another kind, are not done
    expect(texts).toContain('用户是程序员'); expect(texts).toContain('用户上周去爬山了')
    expect(m.notes('tuling')).toHaveLength(notesBefore)
    expect(m.relationship('tuling')).toBe('用户是个爱喝咖啡、经常熬夜的程序员，和TA相处很轻松。')
    expect(m.needsTidy('tuling', '2026-11-21')).toBe(false)
    m.merge('tuling', [{ kind: 'profile', text: '用户养了一只猫', importance: 2 }]); expect(m.needsTidy('tuling', '2026-11-22')).toBe(true)
  })
  test('a broken answer changes nothing; sensitive text never becomes the relationship; the prompt lists what it may touch', () => {
    expect(parseTidy('今天没什么要整理的')).toEqual({ ops: [], relationship: '' })
    expect(parseTidy('{"ops":[],"relationship":"用户的银行卡号是 6222021234567890"}').relationship).toBe('')
    const prompt = tidyPrompt('2026-11-21', [{ ref: 'm1', memory: memory('profile', '用户喜欢猫', { pinned: true }) }], '用户很温柔')
    expect(prompt).toContain('[m1] profile 2026-11-01 固定：用户喜欢猫'); expect(prompt).toContain('上次写的是：用户很温柔')
    expect(parseOps('[{"op":"add","kind":"diary","text":"x"}]')).toEqual([])
  })
  test('the relationship leads her prompt and counts against the budget; the user can edit or clear it', () => {
    const prompt = memoryPrompt([memory('profile', '用户叫阿枫')], undefined, '用户嘴硬心软')
    expect(prompt.indexOf('“你”指用户）：用户嘴硬心软')).toBeLessThan(prompt.indexOf('关于用户：用户叫阿枫'))
    expect(memoryPrompt([], undefined, '用户嘴硬心软')).toContain('用户嘴硬心软')
    const m = new CharacterMemory(folder(), () => '2026-11-21')
    m.setRelationship('tuling', '用户最近很忙'); expect(m.relationship('tuling')).toBe('用户最近很忙')
    expect(() => m.setRelationship('tuling', '用户的密码是 123456')).toThrow(/请不要让 TA 记/)
    m.setRelationship('tuling', ''); expect(m.relationship('tuling')).toBe('')
  })
})

describe('old conversations and recall by meaning', () => {
  const lines = [
    { role: 'user' as const, text: '我家猫叫咪咪，最近总挑食', at: Date.parse('2026-11-03T10:00:00') },
    { role: 'assistant' as const, text: '咪咪挑食可以试试换个口味的猫粮', at: Date.parse('2026-11-03T10:00:05') },
    { role: 'user' as const, text: '今天去公司加班', at: Date.parse('2026-11-04T10:00:00') },
    { role: 'assistant' as const, text: '辛苦啦', at: Date.parse('2026-11-04T10:00:05') },
    ...Array.from({ length: 30 }, (_, i) => ({ role: (i % 2 ? 'assistant' : 'user') as 'user' | 'assistant', text: '最近的一句话' + i, at: Date.parse('2026-11-20T10:00:00') + i * 1000 })),
  ]
  test('“以前聊过 / 还记得” finds earlier exchanges that her context no longer holds', () => {
    expect(asksAboutPast('我们以前聊过咪咪吗')).toBe(true); expect(asksAboutPast('今天好累')).toBe(false)
    const past = searchPast(lines, '还记得我家咪咪挑食的事吗')
    expect(past).toEqual([{ at: lines[0].at, user: '我家猫叫咪咪，最近总挑食', reply: '咪咪挑食可以试试换个口味的猫粮' }])
    expect(searchPast(lines.slice(-10), '还记得咪咪吗')).toEqual([])   // all still in context
    expect(recallMark([], past)).toMatch(/^\[相关经历：11月3日聊过：用户说“我家猫叫咪咪，最近总挑食”，你说“咪咪挑食/)
  })
  test('meaning counts even without shared words; vectors are cached per character and forgotten with her', () => {
    const exam = memory('event', '用户上周考了驾照科目一'), trip = memory('event', '用户去了杭州旅行')
    expect(relatedEvents([exam, trip], '路考那天好紧张啊', new Set())).toEqual([])
    expect(relatedEvents([exam, trip], '路考那天好紧张啊', new Set(), 3, Date.now(), new Map([[exam.id, SIMILAR + .1], [trip.id, .2]]))).toEqual([exam])
    const film = memory('event', '用户看了一场电影')
    expect(relatedEvents([exam, trip, film], '路考那天好紧张啊', new Set(), 3, Date.now(), new Map([[exam.id, SIMILAR + .1], [film.id, SIMILAR + .05], [trip.id, .2]]))).toEqual([exam])   // meaning alone: only the closest
    expect(cosine([1, 0], [1, 0])).toBe(1); expect(cosine([1, 0], [0, 1])).toBe(0)
    const d = folder(), m = new CharacterMemory(d, () => '2026-11-21')
    m.saveVectors('tuling', 'bge.gguf', { [exam.id]: { t: 'abc', v: [1, 0] } })
    expect(m.vectors('tuling', 'bge.gguf')[exam.id].v).toEqual([1, 0]); expect(m.vectors('tuling', 'other.gguf')).toEqual({})
    m.forget('tuling'); expect(existsSync(join(d, 'tuling.vec.json'))).toBe(false)
  })
})
