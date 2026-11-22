import { generationProjectSchema, type Asset, type GenerationJob, type GenerationNode, type GenerationProject } from '../contracts/index.ts'
import { connectionError, referenceRole } from './graph.ts'

export type H3Reference = { kind: 'image' | 'video' | 'audio'; assetId: string; role?: 'reference' | 'first-frame' | 'last-frame' }
export type H3GenerationRequest = {
  projectId: string
  nodeId: string
  prompt: string
  variant: 'fl2va' | 'ref2va'
  durationSeconds: number
  aspectRatio: '21:9' | '16:9' | '4:3' | '1:1' | '3:4' | '9:16'
  resolution?: Extract<GenerationNode, { kind: 'h3-generate' }>['resolution']
  seed: number
  references: H3Reference[]
}

// Preserve the historical execution order, and let the input UI use the same order.
export function orderedGenerationInputs(project: GenerationProject, nodeId: string) {
  const edges = project.edges.filter(edge => edge.target === nodeId)
  return project.nodes.flatMap(source => {
    const edge = edges.find(item => item.source === source.id)
    return edge ? [{ edge, source }] : []
  })
}

export function generationOutputJob(jobs: GenerationJob[], nodeId: string | undefined, displayedJobId?: string) {
  const versions = jobs.filter(job => job.nodeId === nodeId && job.state === 'succeeded' && job.outputAssetId).sort((a, b) => b.createdAt.localeCompare(a.createdAt))
  return versions.find(job => job.id === displayedJobId) || versions[0]
}

export function createGenerationProject(name = '新的创作'): GenerationProject {
  const promptId = crypto.randomUUID(), generatorId = crypto.randomUUID(), outputId = crypto.randomUUID()
  return {
    id: crypto.randomUUID(), name,
    nodes: [
      { id: promptId, kind: 'prompt', position: { x: 60, y: 110 }, text: '' },
      { id: generatorId, kind: 'h3-generate', position: { x: 350, y: 76 }, prompt: '', variant: 'fl2va', durationSeconds: 6, aspectRatio: '16:9', resolution: '768p', seed: Math.floor(Math.random() * 2147483647) },
      { id: outputId, kind: 'output', position: { x: 680, y: 100 } }
    ],
    edges: [
      { id: crypto.randomUUID(), source: promptId, target: generatorId },
      { id: crypto.randomUUID(), source: generatorId, target: outputId }
    ],
    viewport: { x: 0, y: 0, zoom: 1 }
  }
}

export function compileH3Project(input: GenerationProject, nodeId: string, resolveAsset: (id: string) => Asset, resolveOutput?: (generatorId: string) => Asset | undefined): H3GenerationRequest {
  const project = generationProjectSchema.parse(input)
  for (const edge of project.edges) {
    const error = connectionError({ ...project, edges: project.edges.filter(item => item.id !== edge.id) }, edge.source, edge.target, referenceRole(project, edge), edge.target === nodeId)
    if (error) throw new Error(error)
  }
  const generator = project.nodes.find(node => node.id === nodeId && node.kind === 'h3-generate')
  if (!generator || generator.kind !== 'h3-generate') throw new Error('请选择一个 H3 生成节点')
  const connected = orderedGenerationInputs(project, generator.id).map(item => item.source)
  const prompts = connected.filter((node): node is Extract<GenerationNode, { kind: 'prompt' }> => node.kind === 'prompt').map(node => node.text.trim()).filter(Boolean)
  if (generator.prompt?.trim()) prompts.push(generator.prompt.trim())
  if (!prompts.length) throw new Error('请填写生成描述，或连接已填写的文字节点')
  const references: H3Reference[] = []
  for (const node of connected) {
    if (node.kind === 'h3-generate' || node.kind === 'output') {
      const owner = node.kind === 'h3-generate' ? node.id : project.edges.find(edge => edge.target === node.id)?.source
      const asset = owner ? resolveOutput?.(owner) : undefined
      if (!asset || asset.kind !== 'video') throw new Error('上游节点还没有可用的视频，请先完成上游生成')
      references.push({ kind: 'video', assetId: asset.id })
      continue
    }
    if (!('assetId' in node)) continue
    if (!node.assetId) throw new Error('已连接的参考节点没有素材，请选择素材或断开连接')
    const asset = resolveAsset(node.assetId)
    const expected = node.kind === 'image-reference' ? 'image' : node.kind === 'video-reference' ? 'video' : node.kind === 'audio-reference' ? 'audio' : undefined
    if (!expected) continue
    if (asset.kind !== expected) throw new Error(`${asset.name} 不是${expected === 'image' ? '图片' : expected === 'video' ? '视频' : '音频'}素材`)
    references.push({ kind: expected, assetId: asset.id, ...(node.kind === 'image-reference' ? { role: referenceRole(project, project.edges.find(edge => edge.source === node.id && edge.target === generator.id)!) } : {}) })
  }
  const images = references.filter(reference => reference.kind === 'image')
  const referenceKeys = references.map(reference => `${reference.kind}:${reference.assetId}:${generator.variant === 'fl2va' ? reference.role : 'reference'}`)
  if (new Set(referenceKeys).size !== referenceKeys.length) throw new Error('同一个素材不能重复作为相同用途的参考，请移除重复引用')
  const videos = references.filter(reference => reference.kind === 'video')
  const audio = references.filter(reference => reference.kind === 'audio')
  if (generator.variant === 'fl2va') {
    if (videos.length || audio.length || images.some(image => image.role === 'reference')) throw new Error('首尾帧模式只接受首帧和尾帧图片')
    if (images.length > 2 || new Set(images.map(image => image.role)).size !== images.length) throw new Error('首尾帧模式最多连接一张首帧和一张尾帧')
  } else {
    if (images.length > 9 || videos.length > 3 || audio.length > 3 || references.length > 12) throw new Error('全参考模式最多使用 9 张图片、3 段视频、3 段音频，总计不超过 12 个文件')
    if (audio.length && !images.length && !videos.length) throw new Error('H3 音频参考需要同时连接图片或视频')
  }
  return {
    projectId: project.id,
    nodeId: generator.id,
    prompt: prompts.join('\n\n'),
    variant: generator.variant,
    durationSeconds: generator.durationSeconds,
    aspectRatio: generator.aspectRatio,
    resolution: generator.resolution,
    seed: generator.seed,
    references
  }
}

