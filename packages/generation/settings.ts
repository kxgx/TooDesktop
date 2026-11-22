import type { GenerationNode } from '../contracts/index.ts'

type Generator = Extract<GenerationNode, { kind: 'h3-generate' }>
export const h3Models = [{ value: 'minimax-h3', label: 'MiniMax H3' }] as const
export const h3Capabilities = [
  { value: 'ref2va', label: '全参考', description: '图片、视频与音频参考' },
  { value: 'fl2va', label: '首尾帧', description: '文生视频，或用图片定义首帧与尾帧' }
] as const
export const h3Ratios = ['21:9', '16:9', '4:3', '1:1', '3:4', '9:16'] as const
export const h3Resolutions = ['512p', '768p', '1024p'] as const

/** Explicit presets set the short edge; absent values preserve pre-0.9 projects exactly. */
export function h3CanvasForRatio(aspectRatio: Generator['aspectRatio'], resolution?: Generator['resolution']) {
  const [numerator, denominator] = aspectRatio.split(':').map(Number)
  const ratio = numerator / denominator, shortEdge = resolution ? Number(resolution.slice(0, -1)) : 768
  let width = ratio >= 1 ? shortEdge * ratio : shortEdge
  let height = ratio >= 1 ? shortEdge : shortEdge / ratio
  if (!resolution && width * height > 768 * 1344) {
    const scale = Math.sqrt(768 * 1344 / (width * height))
    width *= scale; height *= scale
  }
  return { width: Math.max(32, Math.round(width / 32) * 32), height: Math.max(32, Math.round(height / 32) * 32) }
}

export function resolutionLabel(resolution?: Generator['resolution']) { return resolution?.toUpperCase() || '自动' }
