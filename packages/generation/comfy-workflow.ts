import { h3CanvasForRatio } from './settings.ts'
export { h3CanvasForRatio } from './settings.ts'
import type { GenerationInput } from './backend.ts'

export type ComfyPromptNode = { class_type: string; inputs: Record<string, unknown>; _meta?: Record<string, unknown> }
export type ComfyPrompt = Record<string, ComfyPromptNode>
export type GenerationFiles = Record<'image' | 'video' | 'audio', string[]>

const requiredMarkers = ['$TOO_PROMPT', '$TOO_SEED', '$TOO_DURATION_FRAMES'] as const

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value)
}

function promptFromTemplate(value: unknown): ComfyPrompt {
  const candidate = isRecord(value) && isRecord(value.prompt) ? value.prompt : value
  if (!isRecord(candidate)) throw new Error('H3 工作流必须是 ComfyUI API JSON')
  const prompt: ComfyPrompt = {}
  for (const [id, node] of Object.entries(candidate)) {
    if (!isRecord(node) || typeof node.class_type !== 'string' || !isRecord(node.inputs)) throw new Error(`H3 工作流节点 ${id} 无效`)
    prompt[id] = { class_type: node.class_type, inputs: node.inputs, ...(isRecord(node._meta) ? { _meta: node._meta } : {}) }
  }
  return prompt
}

function uniqueNode(prompt: ComfyPrompt, classType: string) {
  const matches = Object.entries(prompt).filter(([, node]) => node.class_type === classType)
  if (matches.length !== 1) throw new Error(`H3 工作流需要且只能包含一个 ${classType} 节点`)
  return matches[0] as [string, ComfyPromptNode]
}

function nextNodeId(prompt: ComfyPrompt) {
  let id = 9000
  while (prompt[String(id)]) id++
  return () => {
    while (prompt[String(id)]) id++
    return String(id++)
  }
}

export function h3Frames(durationSeconds: number) {
  const frames = Math.max(5, Math.round(durationSeconds * 24))
  return frames + (5 - frames % 17 + 17) % 17
}

export function compileComfyH3Workflow(raw: unknown, input: GenerationInput, files: GenerationFiles, outputPrefix = 'TooDesktop/H3'): ComfyPrompt {
  for (const kind of ['image', 'video', 'audio'] as const) {
    if (files[kind].length !== input.references.filter(reference => reference.kind === kind).length) throw new Error('参考素材传入数量不一致，请重新提交并复制诊断信息')
  }
  const { width, height } = h3CanvasForRatio(input.aspectRatio, input.resolution)
  const durationFrames = h3Frames(input.durationSeconds)
  const images = input.references.filter(reference => reference.kind === 'image')
  const firstIndex = images.findIndex(reference => reference.role === 'first-frame')
  const lastIndex = images.findIndex(reference => reference.role === 'last-frame')
  const replacements = new Map<string, unknown>([
    ['$TOO_PROMPT', input.prompt],
    ['$TOO_SEED', input.seed],
    ['$TOO_DURATION_SECONDS', input.durationSeconds],
    ['$TOO_DURATION_FRAMES', durationFrames],
    ['$TOO_WIDTH', width],
    ['$TOO_HEIGHT', height],
    ['$TOO_FIRST_FRAME', firstIndex >= 0 ? files.image[firstIndex] : ''],
    ['$TOO_LAST_FRAME', lastIndex >= 0 ? files.image[lastIndex] : ''],
    ['$TOO_OUTPUT_PREFIX', outputPrefix]
  ])
  const found = new Set<string>()
  const replace = (value: unknown): unknown => {
    if (typeof value === 'string' && replacements.has(value)) {
      found.add(value)
      return replacements.get(value)
    }
    if (Array.isArray(value)) return value.map(replace)
    if (isRecord(value)) return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, replace(entry)]))
    return value
  }
  const prompt = promptFromTemplate(replace(raw))
  for (const marker of requiredMarkers) {
    if (!found.has(marker) && !(marker === '$TOO_DURATION_FRAMES' && found.has('$TOO_DURATION_SECONDS'))) throw new Error(`生成包工作流缺少必要绑定 ${marker}`)
  }

  if (input.resolution && (!found.has('$TOO_WIDTH') || !found.has('$TOO_HEIGHT'))) throw new Error('当前工作流缺少分辨率绑定，请更新生成包')

  if (input.variant === 'fl2va') {
    const [, generator] = uniqueNode(prompt, 'MiniMaxH3ImageToVideo')
    for (const [inputName, marker] of [['first_frame', '$TOO_FIRST_FRAME'], ['last_frame', '$TOO_LAST_FRAME']] as const) {
      const loader = Object.entries(prompt).find(([, node]) => node.class_type === 'LoadImage' && node.inputs.image === replacements.get(marker))
      if (replacements.get(marker)) {
        if (!found.has(marker) || !loader) throw new Error(`首尾帧工作流缺少 ${marker} 图片加载节点`)
        generator.inputs[inputName] = [loader[0], 0]
      } else {
        delete generator.inputs[inputName]
        if (loader) delete prompt[loader[0]]
      }
    }
    return prompt
  }

  const [, generator] = uniqueNode(prompt, 'MiniMaxH3ReferenceToVideo')
  const adaptVideo = isRecord(raw) && raw.reference_video_adapter === 'TooDesktopReferenceVideo'
  const allocate = nextNodeId(prompt)
  for (let index = 0; index < files.image.length; index++) {
    const loaderId = allocate()
    prompt[loaderId] = { class_type: 'LoadImage', inputs: { image: files.image[index] }, _meta: { title: `TooDesktop 参考图片 ${index + 1}` } }
    generator.inputs[`ref_images.ref_image_${index}`] = [loaderId, 0]
  }
  for (let index = 0; index < files.video.length; index++) {
    const loaderId = allocate(), componentsId = allocate(), preparedId = allocate()
    prompt[loaderId] = { class_type: 'LoadVideo', inputs: { file: files.video[index] }, _meta: { title: `TooDesktop 参考视频 ${index + 1}` } }
    prompt[componentsId] = { class_type: 'GetVideoComponents', inputs: { video: [loaderId, 0] }, _meta: { title: `TooDesktop 拆分参考视频 ${index + 1}` } }
    if (adaptVideo) prompt[preparedId] = { class_type: 'TooDesktopReferenceVideo', inputs: { images: [componentsId, 0], audio: [componentsId, 1], fps: [componentsId, 2], max_frames: durationFrames }, _meta: { title: `TooDesktop 适配参考视频 ${index + 1}` } }
    generator.inputs[`ref_videos.ref_video_${index}`] = [adaptVideo ? preparedId : componentsId, 0]
    generator.inputs[`ref_video_audios.ref_video_audio_${index}`] = [adaptVideo ? preparedId : componentsId, 1]
  }
  for (let index = 0; index < files.audio.length; index++) {
    const loaderId = allocate()
    prompt[loaderId] = { class_type: 'LoadAudio', inputs: { audio: files.audio[index] }, _meta: { title: `TooDesktop 参考音频 ${index + 1}` } }
    generator.inputs[`ref_audios.ref_audio_${index}`] = [loaderId, 0]
  }
  return prompt
}
