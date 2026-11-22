import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, extname, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { CharacterLibrary, type CharacterLibraryOptions, type CharacterOutfitRecord } from '../packages/core/characters.ts'
import { fillTemplate, generationTemplates, imageRequest } from '../packages/core/generation-templates.ts'
import { characterVideoProject } from '../packages/generation/character-project.ts'
import { h3CanvasForRatio } from '../packages/generation/settings.ts'
import { generationProjectSchema, type Asset } from '../packages/contracts/index.ts'

// Generation templates and 创建角色's pictures (candidates, 用这个).
const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
const temp = () => { const d = mkdtempSync(join(tmpdir(), 'character-studio-')); dirs.push(d); return d }

function fakeAssets(root: string) {
  const assets = new Map<string, Asset & { path: string }>()
  const kindOf = (ext: string): Asset['kind'] => ['.png', '.jpg'].includes(ext) ? 'image' : ext === '.wav' ? 'audio' : 'video'
  const add = (name: string) => {
    const id = randomUUID(), path = join(root, 'library', id + extname(name))
    mkdirSync(join(root, 'library'), { recursive: true }); writeFileSync(path, name)
    assets.set(id, { id, name: basename(name, extname(name)), kind: kindOf(extname(name)), createdAt: '', bytes: 1, width: 1, height: 1, durationMs: 6000, url: `too-asset://media/${id}`, thumbnail: '', source: 'import', path } as Asset & { path: string })
    return id
  }
  const removed: string[] = []
  return { add, removed, has: (id: string) => assets.has(id), port: { get: (id: string) => assets.get(id), path: (id: string) => assets.get(id)!.path, importFile: async (path: string) => assets.get(add(basename(path)))!, remove: async (id: string) => { removed.push(id); assets.delete(id) } } }
}
type Outfit = CharacterOutfitRecord & { owner: string }
function open(root: string, assets: ReturnType<typeof fakeAssets>, studio?: CharacterLibraryOptions['studio'], outfits: Outfit[] = []) {
  const library = new CharacterLibrary({
    root: join(root, 'characters'), assets: assets.port,
    outfits: {
      list: id => outfits.filter(o => o.owner === id),
      add: (owner, name, assetId, dailies) => { outfits.push({ owner, id: 'custom-' + randomUUID(), name, assetId, dailies }) },
      removeAll: owner => { for (let i = outfits.length - 1; i >= 0; i--) if (outfits[i].owner === owner) outfits.splice(i, 1) },
      setArt: (id, assetId) => { const o = outfits.find(x => x.id === id); if (o) o.assetId = assetId },
    },
    builtin: () => ({ outfits: 13, videos: 9, outfitIds: ['shirt-v1'] }),
    dialogs: { save: async () => undefined, open: async () => [] },
    draft: async () => ({ persona: 'p', greeting: 'g', examples: [] }),
    generation: async () => 'project',
    ...(studio ? { studio } : {}),
    changed: () => {}, activated: () => {}, removed: () => {},
  })
  return { library, outfits }
}
const newCharacter = (extra: Record<string, unknown> = {}) => ({ name: '小雪', source: { description: '银发猫耳少女' }, card: { persona: '', greeting: '', examples: [] }, clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: true, status: 'draft' as const, ...extra })
/** A PCM WAV of the given length (24 kHz mono 16-bit). */
function wav(seconds: number) {
  const data = Math.round(seconds * 48000), b = Buffer.alloc(44 + data)
  b.write('RIFF', 0); b.writeUInt32LE(36 + data, 4); b.write('WAVE', 8); b.write('fmt ', 12); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22)
  b.writeUInt32LE(24000, 24); b.writeUInt32LE(48000, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(data, 40)
  return b
}

describe('generation templates', () => {
  test('the user fills only the blanks: name, appearance, reference and style; the rest is fixed', () => {
    const t = generationTemplates.templates.cover
    const plain = fillTemplate(t, { name: '小雪', appearance: '银白短发，猫耳' })
    expect(plain).toContain('小雪'); expect(plain).toContain('外观：银白短发，猫耳。'); expect(plain).toContain('透明背景')
    expect(plain).not.toContain(t.reference!); expect(plain).toContain(t.style.realistic); expect(plain).not.toMatch(/\{\w+\}/)
    const anime = fillTemplate(t, { name: '小雪', withReference: true, anime: true })
    expect(anime).toContain(t.reference!); expect(anime).toContain(t.style.anime); expect(anime).not.toContain('外观：')
    expect(imageRequest('cover', { name: '小雪' })).toMatchObject({ model: 'gpt-image-2-5-sunburst-t2i-kie', aspectRatio: '9:16', resolution: '2K', background: 'transparent' })
    expect(imageRequest('turnaround', { name: '小雪', model: 'seedream-5-pro-kie' })).toMatchObject({ model: 'seedream-5-pro-kie', aspectRatio: '4:3', resolution: '2K' })
    expect(imageRequest('turnaround', { name: '小雪' })).not.toHaveProperty('background')
    expect(generationTemplates.templates.idle).toMatchObject({ kind: 'video', durationSeconds: 6, resolution: '768p', aspectRatio: '16:9' })
  })

  test('character videos run on the local engine at 768p by default', () => {
    expect(h3CanvasForRatio('16:9', '768p')).toEqual({ width: 1376, height: 768 })
    const project = characterVideoProject({ name: '小雪', source: { description: '' } }, 'idle', undefined, undefined, '1024p')
    expect(generationProjectSchema.parse(project).nodes.find(n => n.kind === 'h3-generate')).toMatchObject({ resolution: '1024p', durationSeconds: 6 })
    expect(characterVideoProject({ name: '小雪', source: { description: '' } }, 'idle').nodes.find(n => n.kind === 'h3-generate')).toMatchObject({ resolution: '768p' })
  })
})

describe('创建角色 pictures', () => {
  test('a turnaround follows her reference picture, the cover follows the turnaround; four candidates at most', async () => {
    const root = temp(), assets = fakeAssets(root), calls: { prompt: string; references: string[]; model: string }[] = []
    const image = vi.fn(async (input: { prompt: string; references: string[]; model: string }) => { calls.push(input); return assets.port.get(assets.add('pic.png'))! })
    const { library, outfits } = open(root, assets, { appearance: vi.fn(), image })
    const reference = assets.add('ref.png')
    const { id } = await library.command({ type: 'character.save', character: newCharacter({ source: { description: '银发', imageAssetId: reference } }) }) as { id: string }

    const first = await library.command({ type: 'character.image', id, kind: 'turnaround', appearance: '' }) as { assetId: string }
    expect(calls[0].references).toEqual([reference]); expect(calls[0].prompt).toContain('以参考图里的角色为准'); expect(calls[0].model).toBe('nano-banana-pro-kie')
    const more: string[] = []
    for (let i = 0; i < 4; i++) more.push((await library.command({ type: 'character.image', id, kind: 'turnaround', appearance: '', model: 'seedream-5-pro-kie' }) as { assetId: string }).assetId)
    expect(library.snapshot().candidates[id].turnaround).toEqual(more)          // newest four kept
    expect(assets.removed).toEqual([first.assetId]); expect(calls[1].model).toBe('seedream-5-pro-kie')

    await library.command({ type: 'character.image.use', id, kind: 'turnaround', assetId: more[0] })
    expect(library.get(id)!.turnaroundAssetId).toBe(more[0])
    expect(library.snapshot().candidates[id].turnaround).not.toContain(more[0])   // chosen = kept for good
    const cover = await library.command({ type: 'character.image', id, kind: 'cover', appearance: '猫耳' }) as { assetId: string }
    expect(calls.at(-1)!.references).toEqual([more[0]]); expect(calls.at(-1)!.prompt).toContain('外观：猫耳。')

    await library.command({ type: 'character.image.use', id, kind: 'cover', assetId: cover.assetId })
    expect(library.get(id)!.portraitAssetId).toBe(cover.assetId)
    expect(outfits).toMatchObject([{ owner: id, name: '默认服装', assetId: cover.assetId }]); expect(library.snapshot().defaultOutfits[id]).toBe(outfits[0].id)
    const other = await library.command({ type: 'character.image', id, kind: 'cover', appearance: '' }) as { assetId: string }
    await library.command({ type: 'character.image.use', id, kind: 'cover', assetId: other.assetId })
    expect(outfits).toHaveLength(1); expect(outfits[0].assetId).toBe(other.assetId)  // the default outfit follows her cover

    const leftover = library.snapshot().candidates[id].turnaround!
    await library.command({ type: 'character.remove', id })
    for (const x of leftover) expect(assets.has(x)).toBe(false)                    // pictures never chosen go with her
    expect(assets.has(more[0])).toBe(true); expect(library.snapshot().candidates[id]).toBeUndefined()
  })

  test('nothing to draw from, no studio, or a slot already busy: clear sentences, nothing generated', async () => {
    const root = temp(), assets = fakeAssets(root)
    let release!: () => void
    const image = vi.fn(() => new Promise<Asset>(resolve => { release = () => resolve(assets.port.get(assets.add('pic.png'))!) }))
    const { library } = open(root, assets, { appearance: vi.fn(), image })
    const { id } = await library.command({ type: 'character.save', character: newCharacter() }) as { id: string }
    await expect(library.command({ type: 'character.image', id, kind: 'turnaround', appearance: '' })).rejects.toThrow('外观描述')
    await expect(library.command({ type: 'character.image', id, kind: 'cover', appearance: '' })).rejects.toThrow('三视图')
    const running = library.command({ type: 'character.image', id, kind: 'turnaround', appearance: '银发' })
    await expect(library.command({ type: 'character.image', id, kind: 'turnaround', appearance: '银发' })).rejects.toThrow('正在生成')
    release(); await running
    const bare = open(temp(), fakeAssets(temp())).library
    const saved = await bare.command({ type: 'character.save', character: newCharacter() }) as { id: string }
    await expect(bare.command({ type: 'character.image', id: saved.id, kind: 'turnaround', appearance: '银发' })).rejects.toThrow('AI 帮忙暂不可用')
  })

  test('appearance passes through', async () => {
    const root = temp(), assets = fakeAssets(root)
    const studio = { appearance: vi.fn(async () => '  银发猫耳  '), image: vi.fn() }
    const { library } = open(root, assets, studio)
    expect(await library.command({ type: 'character.appearance', name: '小雪', intro: '银发' })).toEqual({ text: '银发猫耳' })
  })

  test('a preset voice is saved with her and survives a save', async () => {
    const root = temp(), assets = fakeAssets(root)
    const { library } = open(root, assets)
    const { id } = await library.command({ type: 'character.save', character: newCharacter({ voice: { preset: 'Cherry' } }) }) as { id: string }
    expect(library.get(id)!.voice.preset).toBe('Cherry')
    await expect(library.command({ type: 'character.save', character: newCharacter({ voice: { preset: 'bad voice!' } }) })).rejects.toThrow()
  })
})
