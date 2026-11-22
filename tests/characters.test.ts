import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, extname, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { afterEach, describe, expect, test } from 'vitest'
import { CharacterLibrary, characterAssetIds, type CharacterOutfitRecord } from '../packages/core/characters.ts'
import { cardPrompt, expressionPrompt, parseCharacterCard, sentenceExpression, timeStamp, userPrompt, withoutExpressionTags, withoutPartialTag, withoutTimeStamp } from '../packages/core/character-prompt.ts'
import { characterVideoProject, characterVideoPrompt } from '../packages/generation/character-project.ts'
import type { CharacterDraft } from '../packages/contracts/characters.ts'
import type { Asset } from '../packages/contracts/index.ts'

const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
function temp() { const d = mkdtempSync(join(tmpdir(), 'characters-')); dirs.push(d); return d }

/** A tiny asset library on disk: what the character library needs from the real store. */
function fakeAssets(root: string) {
  const assets = new Map<string, Asset & { path: string }>()
  const kindOf = (ext: string): Asset['kind'] => ['.png', '.jpg', '.webp'].includes(ext) ? 'image' : ['.wav', '.mp3'].includes(ext) ? 'audio' : 'video'
  const add = (name: string, durationMs: number | null = null, body = name) => {
    const id = randomUUID(), path = join(root, 'library', id + extname(name))
    mkdirSync(join(root, 'library'), { recursive: true }); writeFileSync(path, body)
    assets.set(id, { id, name: basename(name, extname(name)), kind: kindOf(extname(name)), createdAt: new Date().toISOString(), bytes: body.length, width: 1, height: 1, durationMs, url: `too-asset://media/${id}`, thumbnail: '', source: 'import', path })
    return id
  }
  return {
    assets, add,
    port: {
      get: (id: string) => assets.get(id),
      path: (id: string) => assets.get(id)!.path,
      importFile: async (path: string) => { const a = assets.get(add(basename(path), extname(path) === '.wav' ? 5000 : 3000, readFileSync(path, 'utf8')))!; return a },
      remove: async (id: string) => { assets.delete(id) },
    },
  }
}
function library(root: string, assets: ReturnType<typeof fakeAssets>, events: string[] = [], files: { save?: string; open?: string[] } = {}) {
  const outfits: (CharacterOutfitRecord & { owner: string })[] = []
  const lib = new CharacterLibrary({
    root: join(root, 'characters'), assets: assets.port,
    outfits: {
      list: id => outfits.filter(o => o.owner === id),
      add: (owner, name, assetId, dailies) => { outfits.push({ owner, id: 'custom-' + randomUUID(), name, assetId, dailies }) },
      removeAll: owner => { for (let i = outfits.length - 1; i >= 0; i--) if (outfits[i].owner === owner) outfits.splice(i, 1) },
    },
    builtin: () => ({ outfits: 14, videos: 9 }),
    dialogs: { save: async () => files.save, open: async () => files.open ?? [] },
    draft: async () => ({ persona: 'p', greeting: 'g', examples: [] }),
    generation: async () => 'project',
    changed: () => events.push('changed'), activated: () => events.push('activated'), removed: id => events.push('removed:' + id),
  })
  return { lib, outfits }
}
const draft = (patch: Partial<CharacterDraft> = {}): CharacterDraft => ({
  name: '小雪', source: { description: '银发猫耳少女' }, card: { persona: '你是小雪。', greeting: '你来啦', examples: [{ user: '早', reply: '早呀' }] },
  clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: true, ...patch,
})

describe('character prompt', () => {
  test('a card brings persona, greeting and examples; the user card and time note follow', () => {
    const card = cardPrompt('小雪', { persona: '你是小雪。', greeting: '你来啦', examples: [{ user: '早', reply: '早呀' }] })
    expect(card).toContain('你是小雪。'); expect(card).toContain('你来啦'); expect(card).toContain('用户：早\n你：早呀')
    expect(cardPrompt('小雪', { persona: '', greeting: '', examples: [] })).toContain('你是小雪')
    expect(userPrompt({ name: '阿杰', profile: '程序员' })).toMatch(/阿杰[\s\S]*程序员[\s\S]*方括号/)
    expect(userPrompt({ name: '', profile: '' }, { timeStamps: false })).toBe('')
  })
  test('expression tags: only moods with material are offered; tags are parsed and never shown', () => {
    expect(expressionPrompt([])).toBe('')
    expect(expressionPrompt(['happy', 'shy'])).toContain('【开心】【害羞】')
    expect(sentenceExpression('【开心】太好啦！')).toEqual({ mood: 'happy', text: '太好啦！' })
    expect(sentenceExpression('[害羞] 才没有呢。')).toEqual({ mood: 'shy', text: '才没有呢。' })
    expect(sentenceExpression('【平静】好的。')).toEqual({ mood: undefined, text: '好的。' })
    expect(withoutExpressionTags('嗯【惊讶】真的吗？')).toBe('嗯真的吗？')
    expect(withoutPartialTag('你好呀【开')).toBe('你好呀')
    expect(withoutPartialTag('【开心】你好')).toBe('你好')
  })
  test('time stamps go in front of the message and come off for display', () => {
    const stamp = timeStamp(new Date(2026, 10, 20, 23, 5))
    expect(stamp).toBe('[现在 2026年11月20日 周五 23:05] ')
    expect(withoutTimeStamp(stamp + '在吗')).toBe('在吗')
    expect(withoutTimeStamp('[现在] 不是时间')).toBe('[现在] 不是时间')
  })
})

describe('AI-written character cards', () => {
  test('plain sections', () => {
    const card = parseCharacterCard(`【设定】
你是小雪，安静的猫耳少女。
【开场白】
“你来啦。”
【示例】
用户：早
她：早呀
用户：累了
她：歇一会儿吧`)
    expect(card).toEqual({ persona: '你是小雪，安静的猫耳少女。', greeting: '你来啦。', examples: [{ user: '早', reply: '早呀' }, { user: '累了', reply: '歇一会儿吧' }] })
  })
  test('markdown, numbering, other headings and her name as the speaker', () => {
    const card = parseCharacterCard(`<think>想一想</think>**【角色设定】**
你是小雪。

**【开场白】**
你来啦～

**【示例对话】**
1. **用户**：早
   **小雪**：早呀
2. 用户：在吗 小雪：在呢`)
    expect(card.persona).toBe('你是小雪。'); expect(card.greeting).toBe('你来啦～')
    expect(card.examples).toEqual([{ user: '早', reply: '早呀' }, { user: '在吗', reply: '在呢' }])
  })
  test('no sections: the whole text is the persona', () => {
    expect(parseCharacterCard('你是小雪，说话很轻。')).toEqual({ persona: '你是小雪，说话很轻。', greeting: '', examples: [] })
  })
})

describe('character video project', () => {
  test('her portrait is the first frame of an H3 project that passes the schema', () => {
    const portrait = randomUUID()
    const project = characterVideoProject({ name: '小雪', source: { description: '银发猫耳少女' }, portraitAssetId: portrait }, 'expression', 'shy')
    expect(project.name).toBe('小雪 · 表情 · 害羞')
    expect(project.nodes.find(n => n.kind === 'image-reference')).toMatchObject({ assetId: portrait })
    expect(project.edges.find(e => e.role === 'first-frame')).toBeTruthy()
    expect(characterVideoPrompt({ name: '小雪', source: { description: '' } }, 'action', undefined, '挥手')).toContain('挥手')
    const bare = characterVideoProject({ name: '小雪', source: { description: '' } }, 'idle')
    expect(bare.nodes.some(n => n.kind === 'image-reference')).toBe(false)
  })
})

describe('character library', () => {
  test('saving needs the statement, checks media kinds and keeps id and creation time', async () => {
    const root = temp(), assets = fakeAssets(root), events: string[] = []
    const { lib } = library(root, assets, events)
    await expect(lib.command({ type: 'character.save', character: draft({ disclaimerAccepted: false }) })).rejects.toThrow('使用声明')
    const video = assets.add('idle.mp4', 3000)
    await expect(lib.command({ type: 'character.save', character: draft({ portraitAssetId: video }) })).rejects.toThrow('不是图片')
    const mp3 = assets.add('voice.mp3', 5000)
    await expect(lib.command({ type: 'character.save', character: draft({ voice: { referenceAssetId: mp3 } }) })).rejects.toThrow('WAV')
    const short = assets.add('short.wav', 1000)
    await expect(lib.command({ type: 'character.save', character: draft({ voice: { referenceAssetId: short } }) })).rejects.toThrow('3–30')
    const { id } = await lib.command({ type: 'character.save', character: draft({ clips: { idle: [video], actions: [] } }) }) as { id: string }
    const created = lib.get(id)!.createdAt
    await lib.command({ type: 'character.save', character: { ...draft({ name: '小雪二号' }), id } })
    expect(lib.get(id)).toMatchObject({ name: '小雪二号', createdAt: created })
    await expect(lib.command({ type: 'character.save', character: { ...draft(), id: 'tuling' } })).rejects.toThrow()
    expect(lib.snapshot().list.map(c => c.name)).toEqual(['图零零', '小雪二号'])
  })

  test('activating and removing: 图零零 is the fallback, her outfits and conversation go with her', async () => {
    const root = temp(), assets = fakeAssets(root), events: string[] = []
    const { lib, outfits } = library(root, assets, events)
    const { id } = await lib.command({ type: 'character.save', character: draft() }) as { id: string }
    outfits.push({ owner: id, id: 'custom-1', name: '睡衣', assetId: assets.add('a.png'), dailies: [] })
    await lib.command({ type: 'character.activate', id })
    expect(lib.active()?.id).toBe(id); expect(events).toContain('activated')
    await expect(lib.command({ type: 'character.remove', id: 'tuling' })).rejects.toThrow('内置')
    events.length = 0
    await lib.command({ type: 'character.remove', id })
    expect(lib.active()).toBeUndefined(); expect(outfits).toHaveLength(0)
    expect(events).toEqual(['changed', 'removed:' + id, 'activated'])
    // A fresh library reads the same file back.
    expect(library(root, assets).lib.snapshot().active).toBe('tuling')
  })

  test('export → import carries the character, her outfits and every file under new ids', async () => {
    const root = temp(), assets = fakeAssets(root)
    const pack = join(root, '小雪.toochar')
    const { lib, outfits } = library(root, assets, [], { save: pack, open: [pack] })
    const portrait = assets.add('立绘.png'), idle = assets.add('待机.mp4', 3000), shy = assets.add('害羞.mp4', 2000), voice = assets.add('声音.wav', 5000), outfit = assets.add('睡衣.png'), daily = assets.add('日常.mp4', 4000)
    const { id } = await lib.command({ type: 'character.save', character: draft({ portraitAssetId: portrait, clips: { idle: [idle], actions: [] }, expressions: [{ mood: 'shy', clipAssetId: shy }], voice: { referenceAssetId: voice } }) }) as { id: string }
    outfits.push({ owner: id, id: 'custom-x', name: '睡衣', assetId: outfit, dailies: [daily] })
    const result = await lib.command({ type: 'character.export', id })
    expect(result).toEqual({ cancelled: false, path: pack, files: 6 }); expect(existsSync(pack)).toBe(true)

    const before = new Set(assets.assets.keys())
    const { added } = await lib.command({ type: 'character.import' }) as { added: string[] }
    expect(added).toEqual(['小雪（导入）'])
    const copy = lib.snapshot().characters.find(c => c.name === '小雪（导入）')!
    expect(copy.id).not.toBe(id); expect(copy.disclaimerAccepted).toBe(true)
    const ids = characterAssetIds(copy)
    expect(ids).toHaveLength(4); for (const x of ids) expect(before.has(x)).toBe(false)
    expect(assets.assets.get(copy.portraitAssetId!)!.name).toBe('立绘')
    expect(copy.expressions).toEqual([{ mood: 'shy', clipAssetId: expect.any(String) }])
    const theirs = outfits.filter(o => o.owner === copy.id)
    expect(theirs).toHaveLength(1); expect(theirs[0].dailies).toHaveLength(1); expect(before.has(theirs[0].assetId)).toBe(false)
  })

  test('a broken package adds nothing, also no half-imported files', async () => {
    const root = temp(), assets = fakeAssets(root)
    const pack = join(root, 'pack.toochar'), bad = join(root, 'bad.toochar')
    const { lib } = library(root, assets, [], { save: pack, open: [bad] })
    const { id } = await lib.command({ type: 'character.save', character: draft({ portraitAssetId: assets.add('a.png') }) }) as { id: string }
    await lib.command({ type: 'character.export', id })
    // Truncate the package: the file list survives at the end, the media does not.
    const bytes = readFileSync(pack); writeFileSync(bad, bytes.subarray(0, 40))
    const count = assets.assets.size
    await expect(lib.command({ type: 'character.import' })).rejects.toThrow()
    expect(assets.assets.size).toBe(count); expect(lib.snapshot().characters).toHaveLength(1)
    writeFileSync(bad, 'not a zip')
    await expect(lib.command({ type: 'character.import' })).rejects.toThrow('角色包')
  })

  test('export and import never run at the same time', async () => {
    const root = temp(), assets = fakeAssets(root)
    let release!: (v: string | undefined) => void
    const { lib } = library(root, assets)
    const { id } = await lib.command({ type: 'character.save', character: draft() }) as { id: string }
    ;(lib as unknown as { o: { dialogs: { save(): Promise<string | undefined> } } }).o.dialogs.save = () => new Promise(r => { release = r })
    const first = lib.command({ type: 'character.export', id })
    await expect(lib.command({ type: 'character.import' })).rejects.toThrow('请稍候')
    release(undefined); await expect(first).resolves.toEqual({ cancelled: true })
  })
})
