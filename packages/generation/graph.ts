import type { GenerationEdge, GenerationNode, GenerationProject, GenerationInputSnapshot } from '../contracts/index.ts'

/** Existing connections retain legacy meaning without making it a material property. */
export function referenceRole(project: GenerationProject, edge: GenerationEdge): NonNullable<GenerationEdge['role']> {
  const source = project.nodes.find(node => node.id === edge.source)
  return edge.role ?? (source?.kind === 'image-reference' ? source.role : undefined) ?? 'reference'
}

/** New connections use the receiving task's slots, never the source's legacy role. */
/** Picture sources: an image material. */
const isImageSource = (node?: GenerationNode) => node?.kind === 'image-reference'

export function newConnectionRole(project: GenerationProject, sourceId: string, targetId: string): GenerationEdge['role'] {
  if (!isImageSource(project.nodes.find(node => node.id === sourceId))) return undefined
  const target = project.nodes.find(node => node.id === targetId)
  if (target?.kind !== 'h3-generate' || target.variant !== 'fl2va') return 'reference'
  const occupied = project.edges.filter(edge => edge.target === targetId).map(edge => referenceRole(project, edge))
  return occupied.includes('first-frame') ? 'last-frame' : 'first-frame'
}

export function connectionError(project: GenerationProject, sourceId: string, targetId: string, role?: 'reference' | 'first-frame' | 'last-frame', validateMode = true): string | undefined {
  const source = project.nodes.find(node => node.id === sourceId), target = project.nodes.find(node => node.id === targetId)
  if (!source || !target || source === target) return '请选择另一个节点'
  if (project.edges.some(edge => edge.source === sourceId && edge.target === targetId)) return '这两个节点已经连接'
  if (target.kind === 'output') {
    if (source.kind !== 'h3-generate') return '结果节点只能连接视频生成'
    if (project.edges.some(edge => edge.target === targetId)) return '一个结果节点只能引用一次生成'
  } else if (target.kind !== 'h3-generate') return '请连接到视频生成节点'
  const seen = new Set<string>()
  const reachesSource = (id: string): boolean => {
    if (id === sourceId) return true
    if (seen.has(id)) return false
    seen.add(id)
    return project.edges.filter(edge => edge.source === id).some(edge => reachesSource(edge.target))
  }
  if (reachesSource(targetId)) return '连接不能形成循环'
  if (validateMode && target.kind === 'h3-generate' && target.variant === 'fl2va' && source.kind !== 'prompt') {
    const imageRole = isImageSource(source) ? role ?? newConnectionRole(project, sourceId, targetId) : undefined
    if (!imageRole || imageRole === 'reference') return '首尾帧模式只接受图片，请连接到首帧或尾帧位置，或切换为全参考能力'
    if (project.edges.some(edge => edge.target === targetId && referenceRole(project, edge) === imageRole)) return `生成任务的${imageRole === 'first-frame' ? '首帧' : '尾帧'}已有图片，请在该输入位置更换图片`
  }
  return undefined
}

/** Validate the entire batch before a caller can commit any of its connections. */
export function planGenerationConnections(project: GenerationProject, sourceIds: string[], targetId: string) {
  const ids = [...new Set(sourceIds)]
  if (!ids.length) throw new Error('请先选择要连接的节点')
  if (ids.includes(targetId)) throw new Error('请选择选区以外的生成节点')
  const target = project.nodes.find(node => node.id === targetId)
  if (target?.kind !== 'h3-generate') throw new Error('请连接到视频生成节点')
  const connections: Omit<GenerationEdge, 'id'>[] = []
  const working = { ...project, edges: [...project.edges] }
  let skipped = 0
  // Visual reading order makes frame allocation predictable for box selection.
  const sources = ids.map(id => { const node = project.nodes.find(node => node.id === id); if (!node) throw new Error('所选节点已不存在'); return node }).sort((a,b) => a.position.y-b.position.y || a.position.x-b.position.x || a.id.localeCompare(b.id))
  for (const source of sources) {
    if (working.edges.some(edge => edge.source === source.id && edge.target === targetId)) { skipped++; continue }
    const role = newConnectionRole(working, source.id, targetId)
    const error = connectionError(working, source.id, targetId, role)
    if (error) throw new Error(error)
    const connection = { source: source.id, target: targetId, ...(role ? { role } : {}) }
    connections.push(connection); working.edges.push({ ...connection, id: `batch-${connections.length}` })
  }
  if (working.edges.length > 128) throw new Error('批量连接后将超过画布的 128 条连线上限')
  const counts = { image:0, video:0, audio:0 }, assets = new Set<string>()
  for (const edge of working.edges.filter(edge => edge.target === targetId)) {
    const source = project.nodes.find(node => node.id === edge.source)!
    if (source.kind === 'prompt') continue
    const kind = isImageSource(source) ? 'image' : source.kind === 'audio-reference' ? 'audio' : 'video'
    counts[kind]++
    if ('assetId' in source && source.assetId) {
      const key = `${source.assetId}:${target.variant === 'fl2va' ? referenceRole(working, edge) : 'reference'}`
      if (assets.has(key)) throw new Error('所选节点包含相同用途的重复素材，请移除重复选择')
      assets.add(key)
    }
  }
  if (target.variant === 'ref2va' && (counts.image > 9 || counts.video > 3 || counts.audio > 3 || counts.image+counts.video+counts.audio > 12)) throw new Error('全参考最多连接 9 张图片、3 段视频、3 段音频，总计 12 个素材；请减少选择')
  return { connections, skipped }
}

export function connectGenerationNodes(project: GenerationProject, sourceIds: string[], targetId: string) {
  const { connections, skipped } = planGenerationConnections(project, sourceIds, targetId)
  return { project: connections.length ? { ...project, edges: [...project.edges, ...connections.map(edge => ({ ...edge, id:crypto.randomUUID() }))] } : project, added: connections.length, skipped }
}

export function newGenerationNode(kind: GenerationNode['kind'], position: { x: number; y: number }): GenerationNode {
  const id = crypto.randomUUID()
  const safePosition = { x: Math.max(-50000, Math.min(50000, position.x)), y: Math.max(-50000, Math.min(50000, position.y)) }
  const base = { id, position: safePosition }
  if (kind === 'prompt') return { ...base, kind, text: '' }
  if (kind === 'image-reference') return { ...base, kind, assetId: null }
  if (kind === 'audio-reference' || kind === 'video-reference') return { ...base, kind, assetId: null }
  if (kind === 'h3-generate') return { ...base, kind, prompt: '', variant: 'ref2va', durationSeconds: 6, aspectRatio: '16:9', resolution: '768p', seed: Math.floor(Math.random() * 2147483647) }
  return { ...base, kind }
}

/** Capability changes only retag this target's edges, never shared source nodes. */
export function changeGenerationCapability(project: GenerationProject, nodeId: string, variant: 'fl2va' | 'ref2va'): GenerationProject {
  const generator = project.nodes.find(node => node.id === nodeId)
  if (generator?.kind !== 'h3-generate') throw new Error('请选择视频生成节点')
  const references = project.edges.filter(edge => edge.target === nodeId && project.nodes.find(node => node.id === edge.source)?.kind !== 'prompt')
  if (variant === 'fl2va' && (references.length > 2 || references.some(edge => !isImageSource(project.nodes.find(node => node.id === edge.source))))) throw new Error('首尾帧能力支持最多两张图片，请先断开视频、音频或多余图片的引用')
  const roles = new Map<string, 'reference' | 'first-frame' | 'last-frame'>()
  const roleOf = (edge: GenerationProject['edges'][number]) => referenceRole(project, edge)
  for (const edge of references) if (variant === 'fl2va' && ['first-frame', 'last-frame'].includes(roleOf(edge) || '') && ![...roles.values()].includes(roleOf(edge) as 'first-frame' | 'last-frame')) roles.set(edge.id, roleOf(edge) as 'first-frame' | 'last-frame')
  for (const edge of references) if (!roles.has(edge.id)) roles.set(edge.id, variant === 'ref2va' ? 'reference' : [...roles.values()].includes('first-frame') ? 'last-frame' : 'first-frame')
  return { ...project, nodes: project.nodes.map(node => node.id === nodeId ? { ...generator, variant } : node), edges: project.edges.map(edge => roles.has(edge.id) && isImageSource(project.nodes.find(node => node.id === edge.source)) ? { ...edge, role: roles.get(edge.id)! } : edge) }
}

export function duplicateGenerationBranch(project: GenerationProject, id: string): { project: GenerationProject; nodeId: string } {
  const source = project.nodes.find(node => node.id === id)
  if (!source) throw new Error('所选节点已不存在')
  if (project.nodes.length >= 64) throw new Error('每个画布最多包含 64 个节点')
  const node = { ...structuredClone(source), id: crypto.randomUUID(), position: { x: Math.min(50000, source.position.x + 330), y: Math.min(50000, source.position.y + 30) } }
  delete node.resultJobId
  if (node.kind === 'image-reference') delete node.role
  node.name = `${source.name || '未命名'} · 变体`.slice(0, 120)
  const incoming = project.edges.filter(edge => edge.target === id).map(edge => ({ ...edge, id: crypto.randomUUID(), target: node.id }))
  if (project.edges.length + incoming.length > 128) throw new Error('每个画布最多包含 128 条连线')
  return { project: { ...project, nodes: [...project.nodes, node], edges: [...project.edges, ...incoming] }, nodeId: node.id }
}

/** Restore resolved inputs as independent references, leaving shared source nodes untouched. */
export function restoreGenerationInput(project: GenerationProject, nodeId: string, input: GenerationInputSnapshot): GenerationProject {
  const generator = project.nodes.find(node => node.id === nodeId)
  if (generator?.kind !== 'h3-generate') throw new Error('生成节点已不存在')
  if (input.prompt.length > 12000) throw new Error('合并描述超过单节点上限，请保留原有文字节点手动恢复')
  const references = input.references.map((reference, index): GenerationNode => ({ ...newGenerationNode(`${reference.kind}-reference`, { x: generator.position.x - 300, y: generator.position.y + index * 180 }), kind: `${reference.kind}-reference`, assetId: reference.assetId } as GenerationNode))
  const edges = project.edges.filter(edge => edge.target !== nodeId)
  if (project.nodes.length + references.length > 64 || edges.length + references.length > 128) throw new Error('恢复需要新增独立参考节点，画布空间已满')
  const { prompt, variant, durationSeconds, aspectRatio, resolution, seed } = input
  return { ...project, nodes: [...project.nodes.map(node => node.id === nodeId ? { ...generator, prompt, variant, durationSeconds, aspectRatio, resolution, seed } : node), ...references], edges: [...edges, ...references.map((node, index) => ({ id: crypto.randomUUID(), source: node.id, target: nodeId, ...(node.kind === 'image-reference' ? { role: input.references[index].role ?? 'reference' as const } : {}) }))] }
}
