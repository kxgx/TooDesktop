#!/usr/bin/env node
// P6 fixture 生成器（手动运行，只读 TS 模块；**测试本身不运行它、不 spawn**）。
//
//   node --experimental-transform-types --experimental-loader \
//     ./apps/desktop-egui/tools/p6-json-loader.mjs \
//     ./apps/desktop-egui/tools/p6-fixtures.mjs
//
// 产物（全部写在 apps/desktop-egui/tests/fixtures/p6/）：
// - memory-golden.json      character-memory.ts 的提示词/解析/召回逐字输出
// - memory/ts-memory-file.json  CharacterMemory 真实写出的 v2 文件（TS → Rust 互读）
// - chat/root/…             会话指针 + Pi 会话正文 + 本机显示层消息（TS 规则生成）
// - chat/expected.json      TS 剥掉时间戳/表情标记后的期望消息、分页、最近会话
// - characters/legacy-characters.v2.json  本机真实库的只读副本
// - characters/ts-library/characters.v2.json  CharacterLibrary 真实写出的 v2 文件
// - characters/ts-exported.toochar          CharacterLibrary 真实导出的角色包
// - characters/validation.json              characterSchema 的接受/拒绝样例（zod oracle）
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import * as memory from '../../../packages/core/character-memory.ts'
import * as prompt from '../../../packages/core/character-prompt.ts'
import { CharacterLibrary } from '../../../packages/core/characters.ts'
import { characterSchema } from '../../../packages/contracts/characters.ts'

const here = dirname(fileURLToPath(import.meta.url))
const fixtures = join(here, '..', 'tests', 'fixtures', 'p6')
const repoRoot = join(here, '..', '..', '..')
mkdirSync(fixtures, { recursive: true })

const today = '2026-11-28'
const at = (iso) => Date.parse(iso)
const writeJson = (name, value) => {
  const path = join(fixtures, name)
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, JSON.stringify(value, null, 2) + '\n')
}
const uuid = (n) => `${'0123456789abcdef'[n % 16]}${String(n).padStart(7, '0')}-1111-4aaa-8bbb-cccccccccccc`

// ---------------------------------------------------------------------------
// 1. 记忆：提示词 / 解析 / 召回
// ---------------------------------------------------------------------------
const mem = ({ n = 1, ...over }) => ({
  id: uuid(n),
  kind: 'profile',
  text: '',
  importance: 2,
  createdAt: '2026-11-20T10:00:00.000Z',
  updatedAt: '2026-11-20T10:00:00.000Z',
  ...over,
})
const catEvent = mem({ n: 1, kind: 'event', text: '用户和TA去看了猫展', importance: 2, createdAt: '2026-11-27T10:00:00.000Z', updatedAt: '2026-11-27T10:00:00.000Z' })
const seaEvent = mem({ n: 2, kind: 'event', text: '用户去看了海', importance: 3, createdAt: '2026-11-20T10:00:00.000Z', updatedAt: '2026-11-20T10:00:00.000Z' })
const drink = mem({ n: 3, text: '用户喜欢喝冰美式', key: 'drink', pinned: true, updatedAt: '2026-11-26T10:00:00.000Z' })
const promise = mem({ n: 4, kind: 'promise', text: '用户和TA约好周末看电影', due: today, updatedAt: '2026-11-25T10:00:00.000Z' })
const diary = mem({ n: 5, kind: 'diary', text: '用户在猫展很开心', importance: 2, createdAt: '2026-11-27T12:00:00.000Z', updatedAt: '2026-11-27T12:00:00.000Z' })
const items = [catEvent, seaEvent, drink, promise, diary]
const known = items.map((memory, index) => ({ ref: `m${index + 1}`, memory }))

const opsRaw = `好的，结果是：
<think>ignore me</think>
[
  {"op":"add","kind":"profile","text":" 用户喜欢猫 ","importance":2},
  {"op":"add","kind":"nope","text":"坏种类"},
  {"op":"update","ref":"m1","text":"用户喜欢橘猫","importance":3,"due":"2026-12-01"},
  {"op":"delete","ref":"m2"},
  "not an object",
  {"op":"add","kind":"event","text":"用户去看了海","importance":9},
  {"op":"add","kind":"promise","text":"用户和TA约好考试","due":"2026-12-20"}
]`
const diaryRaw = `<think>x</think>{"text":" 用户和TA聊了猫 "}`
const tidyRaw = `{"ops":[{"op":"update","ref":"m1","text":"用户喜欢橘猫"},{"op":"delete","ref":"m2","by":"m1"},{"op":"add","kind":"profile","text":"不许新增"}],"relationship":"  用户最近在备考。  "}`
const searchLines = [
  { role: 'user', text: '上次说的那家猫咖在哪里', at: at('2026-11-10T10:00:00.000Z') },
  { role: 'assistant', text: '在街角，我们周末去', at: at('2026-11-10T10:01:00.000Z') },
  { role: 'user', text: '今天吃什么', at: at('2026-11-11T10:00:00.000Z') },
  { role: 'assistant', text: '都可以', at: at('2026-11-11T10:01:00.000Z') },
  { role: 'user', text: '最近怎么样', at: at('2026-11-12T10:00:00.000Z') },
  { role: 'assistant', text: '挺好的', at: at('2026-11-12T10:01:00.000Z') },
]

const memoryGolden = {
  generatedBy: 'node --experimental-transform-types tools/p6-fixtures.mjs（packages/core/character-memory.ts）',
  generatedAt: new Date().toISOString(),
  today,
  prompts: {
    extraction: { today, known, output: memory.extractionPrompt(today, known) },
    diary: { today, output: memory.diaryPrompt(today) },
    tidy: { today, known, relationship: '上一次的印象', output: memory.tidyPrompt(today, known, '上一次的印象') },
    memory: { budget: memory.PROMPT_BUDGET, relationship: 'TA 觉得用户很温柔。', output: memory.memoryPrompt(items, memory.PROMPT_BUDGET, 'TA 觉得用户很温柔。') },
    due: { today, output: memory.duePrompt(items, today) },
  },
  ops: { raw: opsRaw, parsed: memory.parseOps(opsRaw) },
  diary: { raw: diaryRaw, parsed: memory.parseDiary(diaryRaw), skips: [memory.parseDiary('{"skip":true,"text":"用户和TA聊了猫"}'), memory.parseDiary('{"text":"短"}'), memory.parseDiary('no json')] },
  tidy: { raw: tidyRaw, parsed: memory.parseTidy(tidyRaw) },
  text: {
    fromUser: ['我喜欢猫', '你喜欢猫', '我们去看电影', '你好', '迷你世界', '自己做的', '  我养了一只猫  '].map((text) => [text, memory.fromUser(text)]),
    forUser: ['用户喜欢猫'].map((text) => [text, memory.forUser(text)]),
    kindOf: ['明天要考试', '约好周末看电影', '11月30日面试', '我喜欢猫', '今天面试完了'].map((text) => [text, memory.kindOf(text)]),
    isSensitive: ['用户的密码是 abc123', '验证码 123456', '用户喜欢喝冰美式', '用户住在杭州'].map((text) => [text, memory.isSensitive(text)]),
    worthRecalling: ['还记得我们上次说的吗', '嗯', '好的！', 'ok', '在吗？', '在吗，今天怎么样', '随便聊聊吧今天'].map((text) => [text, memory.worthRecalling(text)]),
    asksAboutPast: ['我们上次聊过的那家店', '今天吃什么'].map((text) => [text, memory.asksAboutPast(text)]),
    explicitMemory: ['记住，我喜欢猫', '忘掉刚才说的', '今天天气不错'].map((text) => [text, memory.explicitMemory.test(text)]),
  },
  reviewSet: { transcript: '用户今天又去看猫展了', ids: memory.reviewSet(items, '用户今天又去看猫展了', 40).map((item) => item.id) },
  relatedEvents: {
    now: at('2026-11-28T10:00:00.000Z'),
    message: '还记得我们去看了什么吗',
    ids: memory.relatedEvents(items, '还记得我们去看了什么吗', new Set(), 3, at('2026-11-28T10:00:00.000Z')).map((item) => item.id),
    semantic: {
      message: '随便聊聊吧今天',
      similar: { [catEvent.id]: 0.2, [seaEvent.id]: 0.9 },
      ids: memory.relatedEvents(items, '随便聊聊吧今天', new Set(), 3, at('2026-11-28T10:00:00.000Z'), new Map([[catEvent.id, 0.2], [seaEvent.id, 0.9]])).map((item) => item.id),
    },
  },
  searchPast: { lines: searchLines, message: '还记得上次说的猫咖吗', recent: 2, limit: 2, talks: memory.searchPast(searchLines, '还记得上次说的猫咖吗', 2, 2) },
  due: { today, soon: { today: memory.dueSoon(items, today).today.map((item) => item.id), tomorrow: memory.dueSoon(items, today).tomorrow.map((item) => item.id), yesterday: memory.dueSoon(items, today).yesterday.map((item) => item.id) } },
  recallMark: { events: [catEvent, diary], past: [{ at: at('2026-11-20T10:00:00.000Z'), user: '你好', reply: '你好呀' }], output: memory.recallMark([catEvent, diary], [{ at: at('2026-11-20T10:00:00.000Z'), user: '你好', reply: '你好呀' }]) },
}
writeJson('memory-golden.json', memoryGolden)

// TS 真实写出的记忆文件（Rust 读取）。
{
  const root = mkdtempSync(join(tmpdir(), 'p6-memory-'))
  const store = new memory.CharacterMemory(root, () => today)
  store.merge('tuling', [
    { kind: 'profile', text: '用户喜欢冰咖啡', importance: 3 },
    { kind: 'promise', text: '用户和TA约好周末看电影', importance: 2, due: '2026-11-29' },
  ], new Date('2026-11-28T10:00:00.000Z'))
  store.addDiary('tuling', '用户和TA聊了周末的计划', at('2026-11-28T11:00:00.000Z'))
  // 原样复制 TS 写出的文件（不带额外换行，Rust 要能逐字节回写）。
  mkdirSync(join(fixtures, 'memory'), { recursive: true })
  writeFileSync(join(fixtures, 'memory', 'ts-memory-file.json'), readFileSync(join(root, 'tuling.json')))
}

// ---------------------------------------------------------------------------
// 2. 聊天：Pi 正文 + 指针 + 显示层消息
// ---------------------------------------------------------------------------
const chatRoot = join(fixtures, 'chat', 'root')
const builtinSession = '123e4567-e89b-42d3-a456-426614174000'
const characterSession = '223e4567-e89b-42d3-a456-426614174000'
const characterId = 'char-323e4567-e89b-42d3-a456-426614174000'
const stamp = prompt.timeStamp(new Date('2026-11-28T10:00:00.000Z'))
const userContent = `${stamp}你好呀`
const relatedContent = '[相关经历：用户喜欢猫] [上一段对话：聊了猫] 再说说'
const assistantTagged = '【开心】你好！'
const assistantParts = '【思考】好啊。'
const lines = [
  { type: 'session', version: 3, timestamp: '2026-11-28T10:00:00.000Z', id: builtinSession, cwd: 'C:/' },
  { type: 'message', id: 'e1', parentId: null, timestamp: '2026-11-28T10:00:01.000Z', message: { role: 'user', content: userContent, timestamp: at('2026-11-28T10:00:01.000Z') } },
  { type: 'message', id: 'e2', parentId: 'e1', timestamp: '2026-11-28T10:00:02.000Z', message: { role: 'assistant', content: assistantTagged, timestamp: at('2026-11-28T10:00:02.000Z') } },
  { type: 'message', id: 'e3', parentId: 'e2', timestamp: '2026-11-28T10:00:03.000Z', message: { role: 'user', content: relatedContent, timestamp: at('2026-11-28T10:00:03.000Z') } },
  { type: 'message', id: 'e4', parentId: 'e3', timestamp: '2026-11-28T10:00:04.000Z', message: { role: 'assistant', content: [{ type: 'text', text: assistantParts }, { type: 'toolCall', name: 'x' }], timestamp: at('2026-11-28T10:00:04.000Z') } },
  { type: 'model_change', id: 'e5', parentId: 'e4', timestamp: '2026-11-28T10:00:05.000Z' },
]
const builtinDir = join(chatRoot, 'agent', 'sessions', builtinSession)
mkdirSync(builtinDir, { recursive: true })
writeFileSync(join(builtinDir, '2026-11-28.jsonl'), lines.map((line) => JSON.stringify(line)).join('\n') + '\nnot json\n')
const characterDir = join(chatRoot, 'agent', 'sessions', characterSession)
mkdirSync(characterDir, { recursive: true })
writeFileSync(join(characterDir, '2026-11-28.jsonl'), JSON.stringify({
  type: 'session', version: 3, timestamp: '2026-11-28T11:00:00.000Z', id: characterSession, cwd: 'C:/',
}) + '\n' + JSON.stringify({
  type: 'message', id: 'c1', parentId: null, timestamp: '2026-11-28T11:00:01.000Z',
  message: { role: 'user', content: '第二段对话开始', timestamp: at('2026-11-28T11:00:01.000Z') },
}) + '\n')
writeFileSync(join(chatRoot, 'session.json'), JSON.stringify({ id: builtinSession }))
writeFileSync(join(chatRoot, `session-${characterId}.json`), JSON.stringify({ id: characterSession }))
const appended = { id: '32323232-3232-4232-8232-323232323232', role: 'assistant', text: '这是本机回执', at: at('2026-11-28T10:00:04.500Z') }
mkdirSync(join(chatRoot, 'chat'), { recursive: true })
writeFileSync(join(chatRoot, 'chat', 'tuling.jsonl'), JSON.stringify(appended) + '\n')
writeFileSync(join(chatRoot, 'chat', `${characterId}.jsonl`), JSON.stringify({ id: '42424242-4242-4242-8242-424242424242', role: 'user', text: '角色自己的一条', at: at('2026-11-28T11:00:02.000Z') }) + '\n')

const expectedMessages = [
  { role: 'user', text: prompt.withoutTimeStamp(userContent), at: at('2026-11-28T10:00:01.000Z') },
  { role: 'assistant', text: prompt.withoutExpressionTags(assistantTagged), at: at('2026-11-28T10:00:02.000Z') },
  { role: 'user', text: prompt.withoutTimeStamp(relatedContent), at: at('2026-11-28T10:00:03.000Z') },
  { role: 'assistant', text: prompt.withoutExpressionTags(assistantParts), at: at('2026-11-28T10:00:04.000Z') },
  appended,
]
writeJson('chat/expected.json', {
  generatedBy: 'node --experimental-transform-types tools/p6-fixtures.mjs（character-prompt.ts）',
  builtinSession,
  characterSession,
  characterId,
  builtin: {
    messages: expectedMessages.slice(0, 4),
    merged: expectedMessages,
    page: { offset: 1, limit: 2, texts: expectedMessages.slice(1, 3).map((message) => message.text) },
    recentLastTexts: expectedMessages.map((message) => message.text),
  },
  character: {
    messages: [{ role: 'user', text: '第二段对话开始', at: at('2026-11-28T11:00:01.000Z') }],
    appended: [{ role: 'user', text: '角色自己的一条', at: at('2026-11-28T11:00:02.000Z') }],
  },
  helpers: {
    timeStamp: stamp,
    withoutTimeStamp: prompt.withoutTimeStamp(`${stamp}你好`),
    withoutExpressionTags: prompt.withoutExpressionTags('【害羞】你好'),
    withoutPartialTag: prompt.withoutPartialTag('你好【开'),
    sentenceExpression: prompt.sentenceExpression('【生气】别这样'),
  },
})

// ---------------------------------------------------------------------------
// 3. 角色：真实库副本 + CharacterLibrary 真实写出/导出的产物 + zod 校验样例
// ---------------------------------------------------------------------------
const legacy = join(repoRoot, '.data', 'app', 'characters', 'characters.v2.json')
if (existsSync(legacy)) {
  mkdirSync(join(fixtures, 'characters'), { recursive: true })
  copyFileSync(legacy, join(fixtures, 'characters', 'legacy-characters.v2.json'))
}

const tinyPng = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64')
const wavBytes = (() => {
  const data = Buffer.alloc(6 * 16000 * 2) // 6 s、16 kHz、单声道、16-bit
  const header = Buffer.alloc(44)
  header.write('RIFF', 0)
  header.writeUInt32LE(36 + data.length, 4)
  header.write('WAVE', 8)
  header.write('fmt ', 12)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20)
  header.writeUInt16LE(1, 22)
  header.writeUInt32LE(16000, 24)
  header.writeUInt32LE(32000, 28)
  header.writeUInt16LE(2, 32)
  header.writeUInt16LE(16, 34)
  header.write('data', 36)
  header.writeUInt32LE(data.length, 40)
  return Buffer.concat([header, data])
})()

{
  const root = mkdtempSync(join(tmpdir(), 'p6-char-'))
  const outDir = mkdtempSync(join(tmpdir(), 'p6-char-out-'))
  const assets = new Map()
  const outfits = []
  const nowIso = () => new Date().toISOString()
  const register = (id, kind, name, path, durationMs) => {
    const asset = { id, name, kind, bytes: readFileSync(path).length, width: kind === 'audio' ? 0 : 1, height: kind === 'audio' ? 0 : 1, durationMs: durationMs ?? null, createdAt: nowIso(), url: `too-asset://media/${id}`, thumbnail: `too-asset://media/${id}/thumb`, source: 'import' }
    assets.set(id, { asset, path })
    return asset
  }
  const importFile = async (path) => {
    const extension = path.slice(path.lastIndexOf('.')).toLowerCase()
    const kind = extension === '.wav' ? 'audio' : extension === '.png' ? 'image' : 'video'
    // 与 TS 的 importFile 一样：把文件复制进素材库，不引用临时文件。
    const stable = join(outDir, 'library', `${assets.size + 1}-${path.split(/[\\/]/).pop()}`)
    mkdirSync(dirname(stable), { recursive: true })
    copyFileSync(path, stable)
    return register(`55555555-5555-4555-8555-${String(assets.size + 1).padStart(12, '0')}`, kind, path.split(/[\\/]/).pop(), stable, kind === 'audio' ? 6000 : null)
  }
  const library = new CharacterLibrary({
    root,
    assets: {
      get: (id) => assets.get(id)?.asset,
      path: (id) => assets.get(id)?.path,
      importFile: (path) => importFile(path),
      remove: async (id) => { assets.delete(id) },
    },
    outfits: {
      list: (id) => outfits.filter((outfit) => outfit.characterId === id),
      add: (id, name, assetId, dailies) => outfits.push({ id: `custom-${'9'.repeat(8)}-9999-4999-8999-${'9'.repeat(12)}`, characterId: id, name, assetId, dailies }),
      removeAll: (id) => { for (let i = outfits.length - 1; i >= 0; i--) if (outfits[i].characterId === id) outfits.splice(i, 1) },
      setArt: (outfitId, assetId) => { const found = outfits.find((outfit) => outfit.id === outfitId); if (found) found.assetId = assetId },
    },
    builtin: () => ({ outfits: 14, videos: 0, outfitIds: [] }),
    selectedOutfit: (id) => outfits.find((outfit) => outfit.characterId === id)?.id,
    dialogs: { save: async (name) => join(outDir, name), open: async () => [] },
    draft: async () => ({ persona: '', greeting: '', examples: [] }),
    generation: async () => 'project',
    changed: () => {},
    activated: () => {},
    removed: () => {},
  })

  // 图片/录音素材：写临时文件后走库的 importFile。
  const picturePath = join(outDir, '小满.png')
  writeFileSync(picturePath, tinyPng)
  const avatarPath = join(outDir, '小满头像.png')
  writeFileSync(avatarPath, tinyPng)
  const outfitArtPath = join(outDir, '小满服装.png')
  writeFileSync(outfitArtPath, tinyPng)
  const wavPath = join(outDir, '小满声音.wav')
  writeFileSync(wavPath, wavBytes)
  const picture = await importFile(picturePath)
  const avatar = await importFile(avatarPath)
  const outfitArt = await importFile(outfitArtPath)
  const voice = await importFile(wavPath)
  outfits.push({ id: 'custom-88888888-8888-4888-8888-888888888888', characterId: 'pending', name: '默认服装', assetId: outfitArt.id, dailies: [] })

  const saved = await library.command({
    type: 'character.save',
    character: {
      name: ' 小满 ',
      source: { imageAssetId: picture.id, description: '一个爱笑的女孩' },
      card: { persona: '你是小满，喜欢猫。', greeting: '你来啦。', examples: [{ user: '在吗', reply: '在呀。' }] },
      portraitAssetId: picture.id,
      avatarAssetId: avatar.id,
      clips: { idle: [], actions: [] },
      expressions: [{ mood: 'happy' }],
      voice: {},
      disclaimerAccepted: true,
      status: 'ready',
      sources: [{ title: '角色设定', site: '本地' }],
    },
  })
  const id = saved.id
  outfits.find((outfit) => outfit.characterId === 'pending').characterId = id
  await library.command({
    type: 'character.prefs',
    id,
    prefs: {
      useWake: true,
      wakeWords: ['小满', '你好小满'],
      wakeCustom: false,
      speak: true,
      permission: 'confirm',
      userName: '',
      userProfile: '',
      greetings: true,
      persona: 'gentle',
      customPersona: '',
      customActions: [],
    },
  })
  await library.command({ type: 'character.voice.save', id, wav: wavBytes.toString('base64'), name: '小满声音', consent: true })
  const exported = await library.command({ type: 'character.export', id })
  if (!exported || exported.cancelled !== false) throw new Error('TS 导出失败')
  mkdirSync(join(fixtures, 'characters', 'ts-library'), { recursive: true })
  copyFileSync(join(root, 'characters.v2.json'), join(fixtures, 'characters', 'ts-library', 'characters.v2.json'))
  copyFileSync(exported.path, join(fixtures, 'characters', 'ts-exported.toochar'))
  console.log('TS 角色库：', id, '包文件数', exported.files)

  // zod 校验样例。
  const base = {
    id: 'char-66666666-6666-4666-8666-666666666666',
    name: ' 小满 ',
    createdAt: '2026-11-28T10:00:00.000Z',
  }
  const cases = [
    ['最小有效', base, true],
    ['完整有效', { ...base, source: { imageAssetId: picture.id, description: '描述' }, card: { persona: '设定', greeting: '你好', examples: [{ user: '在吗', reply: '在' }] }, portraitAssetId: picture.id, clips: { idle: [], actions: [] }, expressions: [{ mood: 'happy' }], voice: { preset: 'voice-1' }, disclaimerAccepted: true, status: 'draft', sources: [{ title: '出处', site: '' }], turnaroundAssetId: picture.id }, true],
    ['名字为空', { ...base, name: '   ' }, false],
    ['名字过长', { ...base, name: '一二三四五六七八九十一二三四五六七八九十一' }, false],
    ['未知字段', { ...base, unknownField: 1 }, false],
    ['id 不对', { ...base, id: 'char-xyz' }, false],
    ['表情重复', { ...base, expressions: [{ mood: 'happy' }, { mood: 'happy' }] }, false],
    ['表情种类不对', { ...base, expressions: [{ mood: 'calm' }] }, false],
    ['待机视频过多', { ...base, clips: { idle: Array.from({ length: 13 }, (_, i) => `77777777-7777-4777-8777-${String(i).padStart(12, '0')}`), actions: [] } }, false],
    ['动作名过长', { ...base, clips: { idle: [], actions: [{ assetId: '77777777-7777-4777-8777-777777777777', label: '一二三四五六七八九十一二三' }] } }, false],
    ['声音预设不对', { ...base, voice: { preset: '有 空格' } }, false],
    ['设定过长', { ...base, card: { persona: '一'.repeat(4001), greeting: '', examples: [] } }, false],
    ['示例过多', { ...base, card: { persona: '', greeting: '', examples: Array.from({ length: 5 }, () => ({ user: '你', reply: '我' })) } }, false],
    ['出处过多', { ...base, sources: Array.from({ length: 21 }, () => ({ title: '出处', site: '' })) }, false],
    ['描述过长', { ...base, source: { description: '一'.repeat(2001) } }, false],
    ['状态不对', { ...base, status: 'done' }, false],
  ]
  const validation = cases.map(([name, value, shouldPass]) => {
    const parsed = characterSchema.safeParse(value)
    return {
      name,
      value,
      expected: shouldPass ? 'accept' : 'reject',
      accepted: parsed.success,
      normalized: parsed.success ? parsed.data : null,
    }
  })
  if (validation.some((item) => (item.expected === 'accept') !== item.accepted)) throw new Error('zod 样例预期与实际不一致：' + JSON.stringify(validation.filter((item) => (item.expected === 'accept') !== item.accepted), null, 2))
  writeJson('characters/validation.json', { generatedBy: 'characterSchema（zod）', cases: validation })
  console.log('zod 校验样例：', validation.length)
}

console.log('P6 fixtures 已写入', fixtures)
