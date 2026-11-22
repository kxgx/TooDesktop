import { randomUUID } from 'node:crypto'
import { characterMoodNames, type Character, type CharacterMood } from '../contracts/characters.ts'
import { generationProjectSchema, type GenerationProject } from '../contracts/index.ts'

export type CharacterVideoPurpose = 'idle' | 'action' | 'expression' | 'daily'
const purposeNames: Record<CharacterVideoPurpose, string> = { idle: '待机', action: '动作', expression: '表情', daily: '日常' }

/** What to ask H3 for, from her description and the purpose (the user edits it on the canvas before generating). */
export function characterVideoPrompt(c: Pick<Character, 'name' | 'source'>, purpose: CharacterVideoPurpose, mood?: CharacterMood, hint?: string) {
  const who = c.source.description.trim() ? `${c.name}（${c.source.description.trim().slice(0, 300)}）` : c.name
  // R027 生成模板 (user 11-21: 「生成的东西，能和我们示例图零零的那种一样，这样就统一了」; style A: 统一构图，默认写实):
  // 图零零's chat and desktop videos — a bright white room with big windows and a white sofa, 16:9, a fixed eye-level
  // camera, small movements, ending on the opening pose so the clip loops. The look of the person follows the first
  // frame (her picture), so an anime character stays anime.
  const room = '明亮的白色房间，大落地窗，柔和的自然光，白色真皮沙发。'
  const shot = '16:9 横屏，镜头固定、平视，人物居中、完整入画；人物的样子和画风与首帧保持一致；动作幅度小、自然连贯，结尾回到开头的姿势，便于循环播放。'
  switch (purpose) {
    case 'idle': return `${room}${who}坐在沙发正中，中景（头到膝）。在原地自然待机：轻轻呼吸、眨眼，偶尔看向镜头微笑。${shot}`
    case 'action': return `${room}${who}在沙发前，中景。做出动作：${hint || '挥手打招呼'}，做完回到开头的姿势。${shot}`
    case 'expression': return `${room}${who}坐在沙发正中，中景（头到膝）。表现出${mood ? characterMoodNames[mood] : '开心'}的表情和小动作，${hint ? hint + '，' : ''}之后回到开头的姿势。${shot}`
    case 'daily': return `${room}${who}在沙发上，镜头稍远，能看到房间。日常片段：${hint || '托着腮发呆，偶尔看向窗外'}。${shot}`
  }
}

/**
 * An AI 创作 project for one of her videos: the prompt, her portrait as the first frame (so the video starts
 * from the same look) and an H3 generator, laid out like a hand-made project. Validated by the project schema.
 * resolution: the local engine's size (768p by default).
 */
export function characterVideoProject(c: Pick<Character, 'name' | 'source' | 'portraitAssetId'>, purpose: CharacterVideoPurpose, mood?: CharacterMood, hint?: string, resolution: '512p' | '768p' | '1024p' = '768p'): GenerationProject {
  const promptId = randomUUID(), generatorId = randomUUID(), outputId = randomUUID()
  const portrait = c.portraitAssetId ?? c.source.imageAssetId
  const imageId = portrait ? randomUUID() : undefined
  const label = purpose === 'expression' && mood ? characterMoodNames[mood] : hint?.slice(0, 20) || purposeNames[purpose]
  return generationProjectSchema.parse({
    id: randomUUID(), name: `${c.name} · ${purposeNames[purpose]}${label !== purposeNames[purpose] ? ' · ' + label : ''}`.slice(0, 120),
    nodes: [
      { id: promptId, kind: 'prompt', position: { x: 60, y: 60 }, text: characterVideoPrompt(c, purpose, mood, hint) },
      ...(imageId ? [{ id: imageId, kind: 'image-reference' as const, position: { x: 60, y: 260 }, assetId: portrait! }] : []),
      { id: generatorId, kind: 'h3-generate', position: { x: 380, y: 120 }, prompt: '', variant: 'fl2va', durationSeconds: 6, aspectRatio: '16:9', resolution, seed: Math.floor(Math.random() * 2147483647) },
      { id: outputId, kind: 'output', position: { x: 720, y: 140 } },
    ],
    edges: [
      { id: randomUUID(), source: promptId, target: generatorId },
      ...(imageId ? [{ id: randomUUID(), source: imageId, target: generatorId, role: 'first-frame' as const }] : []),
      { id: randomUUID(), source: generatorId, target: outputId },
    ],
    viewport: { x: 0, y: 0, zoom: 1 },
  })
}
