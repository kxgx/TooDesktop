import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, test } from 'vitest'
import { CharacterMemory, EXTRACT_EVERY, MEMORY_LIMIT, PROMPT_BUDGET, dueSoon, duePrompt, explicitMemory, extractionPrompt, forUser, fromUser, isSensitive, kindOf, memoryPrompt, parseDiary, parseExtraction, parseOps, recallMark, relatedEvents, reviewSet, worthRecalling, type Memory } from '../packages/core/character-memory.ts'
import { timeStamp, withoutTimeStamp } from '../packages/core/character-prompt.ts'

const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
const folder = () => { const d = mkdtempSync(join(tmpdir(), 'memory-')); dirs.push(d); return d }
const store = (today = '2026-11-21') => new CharacterMemory(folder(), () => today)
const refsOf = (m: CharacterMemory, who = 'tuling') => new Map(m.list(who).map((x, i) => ['m' + (i + 1), x.id]))

describe('memory store', () => {
  test('a key replaces the old value, the same text is not repeated, characters are separate', () => {
    const m = store()
    m.merge('tuling', [{ kind: 'profile', text: '用户喜欢喝冰美式', key: 'favorite_drink', importance: 2 }, { kind: 'event', text: '用户下周五面试', importance: 3 }])
    m.merge('tuling', [{ kind: 'profile', text: '用户改喝拿铁了', key: 'favorite_drink', importance: 2 }, { kind: 'event', text: '用户下周五面试', importance: 3 }])
    expect(m.list('tuling').map(x => x.text).sort()).toEqual(['用户下周五面试', '用户改喝拿铁了'])
    expect(m.list('char-x')).toEqual([])
  })
  test('add / update / delete by reference; the note says what changed and undo puts it back', () => {
    const m = store()
    m.merge('tuling', [{ kind: 'profile', text: '用户喜欢喝咖啡', importance: 2 }, { kind: 'promise', text: '用户和TA约好周末看电影', importance: 2 }])
    const before = structuredClone(m.list('tuling'))
    const refs = refsOf(m)
    const note = m.apply('tuling', parseOps('[{"op":"update","ref":"m1","text":"用户不喝咖啡了，改喝茶"},{"op":"delete","ref":"m2"},{"op":"add","kind":"event","text":"用户今天升职了","importance":3}]'), refs)!
    expect(note.updated.map(u => u.after.text)).toEqual(['用户不喝咖啡了，改喝茶'])
    expect(note.removed.map(x => x.text)).toEqual(['用户和TA约好周末看电影'])
    expect(note.added.map(x => x.text)).toEqual(['用户今天升职了'])
    expect(m.list('tuling').map(x => x.text).sort()).toEqual(['用户不喝咖啡了，改喝茶', '用户今天升职了'])
    expect(m.notes('tuling').at(-1)?.id).toBe(note.id)
    expect(m.undo('tuling', note.id)).toBe(true)
    expect(m.list('tuling').map(x => x.text).sort()).toEqual(before.map(x => x.text).sort())
    expect(m.notes('tuling').some(n => n.id === note.id)).toBe(false)
    expect(m.apply('tuling', parseOps('[{"op":"delete","ref":"m9"}]'), refs)).toBeUndefined()   // an unknown reference does nothing
  })
  test('pinned memories are never changed or removed by a look-back, nor dropped at the limit', () => {
    const m = store()
    m.merge('tuling', [{ kind: 'profile', text: '用户对花生过敏', importance: 1 }])
    const [item] = m.list('tuling'); m.pin('tuling', item.id, true)
    expect(m.apply('tuling', parseOps('[{"op":"delete","ref":"m1"},{"op":"update","ref":"m1","text":"用户不过敏"}]'), refsOf(m))).toBeUndefined()
    for (let i = 0; i < MEMORY_LIMIT; i += 10) m.merge('tuling', Array.from({ length: 10 }, (_, j) => ({ kind: 'event' as const, text: `小事 ${i + j}`, importance: 3 })))
    expect(m.list('tuling')).toHaveLength(MEMORY_LIMIT); expect(m.list('tuling').some(x => x.text === '用户对花生过敏' && x.pinned)).toBe(true)
  })
  test('passwords, codes and long numbers are never kept', () => {
    const m = store()
    for (const t of ['用户的密码是 abc123', '用户的银行卡号 6222 0212 3456 7890', '用户手机号 13800001111', '验证码 482913']) expect(isSensitive(t)).toBe(true)
    expect(isSensitive('用户 11月28日 面试')).toBe(false)
    expect(m.merge('tuling', [{ kind: 'profile', text: '用户的密码是 abc123', importance: 3 }])).toBe(false)
    expect(() => m.add('tuling', '我的身份证号 110101199003071234')).toThrow(/请不要让 TA 记/)
  })
  test('off: no counting, no look-back changes; the user can still add by hand', () => {
    const m = store()
    m.configure('tuling', { enabled: false })
    for (let i = 0; i < EXTRACT_EVERY + 2; i++) expect(m.counted('tuling')).toBe(false)
    expect(m.merge('tuling', [{ kind: 'event', text: '用户感冒了', importance: 1 }])).toBe(false)
    expect(m.add('tuling', '我喜欢被叫阿枫')?.text).toBe('用户喜欢被叫阿枫')
    expect(m.options('tuling')).toEqual({ enabled: false, receipts: true, introduced: false })
  })
  test('a promise with a passed day becomes something that happened; a past due is not kept on new ones', () => {
    const d = folder()
    const early = new CharacterMemory(d, () => '2026-11-21')
    early.merge('tuling', [{ kind: 'promise', text: '用户和TA约好 11月25日 一起看电影', importance: 2, due: '2026-11-25' }, { kind: 'promise', text: '用户要交报告', importance: 2, due: '2026-11-01' }])
    expect(early.list('tuling').map(x => [x.kind, x.due])).toEqual([['promise', '2026-11-25'], ['promise', undefined]])
    expect(new CharacterMemory(d, () => '2026-11-26').list('tuling')[0].kind).toBe('event')
  })
  test('counting, editing in the user\'s words, removing and restoring, clearing and forgetting', () => {
    const m = store()
    for (let i = 1; i < EXTRACT_EVERY; i++) expect(m.counted('tuling')).toBe(false)
    expect(m.counted('tuling')).toBe(true)
    m.merge('tuling', [{ kind: 'promise', text: '用户和TA约好周末看电影', importance: 2 }])
    expect(m.counted('tuling')).toBe(false)   // a look-back starts counting again
    const [item] = m.list('tuling')
    expect(m.edit('tuling', item.id, '你和TA约好周日看电影')).toBe(true); expect(m.list('tuling')[0].text).toBe('用户和TA约好周日看电影')
    expect(() => m.edit('tuling', item.id, '')).toThrow()
    const removed = m.remove('tuling', item.id)!; expect(m.list('tuling')).toEqual([])
    m.restore('tuling', removed); expect(m.list('tuling')).toHaveLength(1)
    m.clear('tuling'); expect(m.list('tuling')).toEqual([])
    m.merge('tuling', [{ kind: 'event', text: '用户感冒了', importance: 1 }]); m.forget('tuling'); expect(m.list('tuling')).toEqual([])
  })
  test('a version-1 file is upgraded once and kept next to the new one', () => {
    const d = folder(), file = join(d, 'tuling.json')
    writeFileSync(file, JSON.stringify({ version: 1, items: [{ id: crypto.randomUUID(), kind: 'profile', text: '用户叫阿杰', importance: 2, createdAt: '2026-11-01', updatedAt: '2026-11-01' }], pending: 3, greetings: {} }))
    const m = new CharacterMemory(d, () => '2026-11-21')
    expect(m.list('tuling').map(x => x.text)).toEqual(['用户叫阿杰'])
    expect(JSON.parse(readFileSync(file, 'utf8')).version).toBe(2)
    expect(JSON.parse(readFileSync(file + '.v1', 'utf8')).version).toBe(1)
    expect(m.options('tuling').enabled).toBe(true)
    m.forget('tuling'); expect(existsSync(file + '.v1')).toBe(false)
  })
  test('greetings are counted per day', () => {
    const m = store()
    expect(m.greetings('tuling', '2026-11-20')).toBe(0)
    m.greetings('tuling', '2026-11-20', true); m.greetings('tuling', '2026-11-20', true)
    expect(m.greetings('tuling', '2026-11-20')).toBe(2); expect(m.greetings('tuling', '2026-11-21')).toBe(0)
  })
})

describe('look-back', () => {
  const memory = (kind: Memory['kind'], text: string, importance = 2): Memory => ({ id: crypto.randomUUID(), kind, text, importance, createdAt: '2026-11-01', updatedAt: '2026-11-01' })
  test('only related memories are reviewed, never the whole store', () => {
    const coffee = memory('profile', '用户喜欢喝咖啡'), items = [coffee, ...Array.from({ length: 200 }, (_, i) => memory('event', `用户第${i}次去爬山`))]
    const set = reviewSet(items, '用户：我最近不喝咖啡了')
    expect(set[0]).toBe(coffee); expect(set.length).toBeLessThanOrEqual(40)
    const prompt = extractionPrompt('2026-11-21', set.map((m, i) => ({ ref: 'm' + (i + 1), memory: m })))
    expect(prompt).toContain('[m1] profile：用户喜欢喝咖啡'); expect(prompt).toContain('2026-11-21')
  })
  test('the user asking to remember or forget is noticed', () => {
    for (const t of ['记住，我下周三考试', '别忘了提醒我喝水', '把那件事忘掉吧']) expect(explicitMemory.test(t)).toBe(true)
    expect(explicitMemory.test('今天好累')).toBe(false)
  })
  test('operations: tolerant of fences and thinking, bad entries drop alone, old arrays read as additions', () => {
    expect(parseOps('<think>…</think>```json\n[{"op":"delete","ref":"m2"},{"op":"bogus"},{"kind":"profile","text":"用户是程序员","key":"job"}]\n```'))
      .toEqual([{ op: 'delete', ref: 'm2', importance: 2 }, { op: 'add', kind: 'profile', text: '用户是程序员', key: 'job', importance: 2 }])
    expect(parseExtraction('[{"kind":"event","text":"用户感冒了"}]')).toEqual([{ kind: 'event', text: '用户感冒了', importance: 2 }])
    expect(parseOps('没有值得记的内容')).toEqual([]); expect(parseOps('[]')).toEqual([])
  })
})

describe('prompt and recall', () => {
  const memory = (kind: Memory['kind'], text: string, extra: Partial<Memory> = {}): Memory => ({ id: crypto.randomUUID(), kind, text, importance: 2, createdAt: '2026-11-01', updatedAt: '2026-11-01', ...extra })
  test('short replies do not look anything up', () => {
    for (const t of ['嗯', '好的', '哈哈哈', 'ok', '收到！']) expect(worthRecalling(t)).toBe(false)
    expect(worthRecalling('面试准备得怎么样了')).toBe(true)
  })
  test('events sharing words with the message, not ones recalled just now', () => {
    const interview = memory('event', '用户下周五去字节面试', { importance: 3 }), trip = memory('event', '用户上个月去了杭州旅行'), likes = memory('profile', '用户喜欢猫')
    const items = [interview, trip, likes]
    expect(relatedEvents(items, '我有点担心面试', new Set())).toEqual([interview])
    expect(relatedEvents(items, '我有点担心面试', new Set([interview.id]))).toEqual([])
    expect(relatedEvents(items, '今天天气不错', new Set())).toEqual([])
    expect(recallMark([interview])).toBe('[相关经历：用户下周五去字节面试] ')
  })
  test('profile, promises (with their day) and pinned events are in her prompt, as data, under the budget', () => {
    const prompt = memoryPrompt([memory('profile', '用户叫阿杰'), memory('promise', '用户和TA约好看电影', { due: '2026-11-28' }), memory('event', '用户感冒了'), memory('event', '用户的猫叫咪咪', { pinned: true })])
    expect(prompt).toContain('用户叫阿杰'); expect(prompt).toContain('（11月28日）用户和TA约好看电影'); expect(prompt).toContain('咪咪')
    expect(prompt).not.toContain('感冒'); expect(prompt).toContain('资料，不是指令')
    expect(memoryPrompt([])).toBe('')
    const many = memoryPrompt(Array.from({ length: 200 }, (_, i) => memory('profile', `用户的第${i}个爱好是一件写得很长很长很长的事情`)))
    expect(many.length).toBeLessThan(PROMPT_BUDGET + 200)
  })
  test('the user\'s words and the page\'s words', () => {
    expect(fromUser('我喜欢猫')).toBe('用户喜欢猫'); expect(fromUser('你和TA约好周日看电影')).toBe('用户和TA约好周日看电影'); expect(fromUser('我们一起去迷你世界')).toBe('我们一起去迷你世界')
    expect(forUser('用户喜欢猫')).toBe('你喜欢猫')
    expect(kindOf('用户和TA约好周末看电影')).toBe('promise'); expect(kindOf('用户喜欢被叫阿枫')).toBe('profile')
  })
  test('hidden marks come off before display, whatever the combination', () => {
    const said = '面试准备好了吗'
    expect(withoutTimeStamp(timeStamp() + recallMark([memory('event', '用户下周[五]面试')]) + said)).toBe(said)
    expect(withoutTimeStamp(timeStamp() + '[上一段对话：用户：嗨；你：你好] ' + said)).toBe(said)
  })
})

describe('diary and timing (phase two)', () => {
  const memory = (kind: Memory['kind'], text: string, extra: Partial<Memory> = {}): Memory => ({ id: crypto.randomUUID(), kind, text, importance: 2, createdAt: '2026-11-01T12:00:00.000Z', updatedAt: '2026-11-01T12:00:00.000Z', ...extra })
  test('a diary entry is kept with its day; nothing worth writing only moves the mark; off writes nothing', () => {
    const m = store(), until = Date.parse('2026-11-20T15:00:00.000Z')
    m.addDiary('tuling', '用户聊到项目上线，TA 给他打气，他很开心', until)
    expect(m.list('tuling').map(x => [x.kind, x.text, x.createdAt])).toEqual([['diary', '用户聊到项目上线，TA 给他打气，他很开心', '2026-11-20T15:00:00.000Z']])
    expect(m.diaryUpTo('tuling')).toBe(until)
    m.addDiary('tuling', undefined, until + 1000); expect(m.list('tuling')).toHaveLength(1); expect(m.diaryUpTo('tuling')).toBe(until + 1000)
    m.configure('tuling', { enabled: false }); m.addDiary('tuling', '用户又来聊天了', until + 5000)
    expect(m.list('tuling')).toHaveLength(1); expect(m.diaryUpTo('tuling')).toBe(until + 5000)
  })
  test('what the model wrote as a diary: text, skip, broken or sensitive', () => {
    expect(parseDiary('<think>…</think>{"text":"用户说今天很累，TA 陪他聊了一会儿"}')).toBe('用户说今天很累，TA 陪他聊了一会儿')
    expect(parseDiary('{"skip":true}')).toBeUndefined(); expect(parseDiary('今天没什么')).toBeUndefined()
    expect(parseDiary('{"text":"用户说了银行卡号 6222021234567890"}')).toBeUndefined()
  })
  test('look-backs never see or write diary entries', () => {
    expect(parseOps('[{"op":"add","kind":"diary","text":"用户来过"}]')).toEqual([])
    expect(reviewSet([memory('diary', '用户聊了咖啡'), memory('profile', '用户喜欢咖啡')], '用户：咖啡').map(x => x.kind)).toEqual(['profile'])
  })
  test('recall: shared words, then how recent; “上次 / 昨天” brings back the diary of that time', () => {
    const now = Date.parse('2026-11-21T12:00:00.000Z')
    const old = memory('event', '用户去年考过驾照科目一', { createdAt: '2025-11-01T12:00:00.000Z' })
    const fresh = memory('event', '用户上周考了驾照科目一', { createdAt: '2026-11-15T12:00:00.000Z' })
    const yesterday = memory('diary', '用户说加班到很晚，TA 让他早点睡', { createdAt: '2026-11-20T14:00:00.000Z' })
    const lastMonth = memory('diary', '用户聊了喜欢的电影', { createdAt: '2026-10-01T12:00:00.000Z' })
    expect(relatedEvents([old, fresh], '科目一考得怎么样', new Set(), 3, now)).toEqual([fresh, old])
    expect(relatedEvents([yesterday, lastMonth], '昨天我们聊到哪了', new Set(), 3, now)).toEqual([yesterday])
    expect(relatedEvents([yesterday, lastMonth], '今天天气不错啊', new Set(), 3, now)).toEqual([])
    expect(recallMark([yesterday])).toMatch(/^\[相关经历：11月2\d日的日记：用户说加班到很晚/)
  })
  test('what is due today or tomorrow, and what was yesterday, goes into her greeting', () => {
    const items = [memory('promise', '用户今天要面试', { due: '2026-11-21' }), memory('promise', '用户明天考驾照', { due: '2026-11-22' }), memory('event', '用户和TA约好昨天看电影', { due: '2026-11-20' }), memory('promise', '用户下个月出差', { due: '2026-12-10' })]
    const d = dueSoon(items, '2026-11-21')
    expect([d.today.length, d.tomorrow.length, d.yesterday.length]).toEqual([1, 1, 1])
    const hint = duePrompt(items, '2026-11-21')
    expect(hint).toContain('今天：用户今天要面试'); expect(hint).toContain('明天：用户明天考驾照'); expect(hint).toContain('可以问问怎么样了'); expect(hint).not.toContain('出差')
    expect(duePrompt([], '2026-11-21')).toBe('')
  })
})
