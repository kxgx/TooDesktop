import { describe, expect, it } from 'vitest'
import { generationProjectSchema, type Asset } from '../packages/contracts/index.ts'
import { compileH3Project, createGenerationProject } from '../packages/generation/project.ts'
import { changeGenerationCapability, connectGenerationNodes, connectionError, duplicateGenerationBranch, newConnectionRole, newGenerationNode, planGenerationConnections, restoreGenerationInput } from '../packages/generation/graph.ts'

describe('media workflow graph', () => {
  it('connects a whole selection in visual order, skips existing edges and keeps shared materials intact', () => {
    const project=createGenerationProject(), generator=project.nodes.find(node=>node.kind==='h3-generate')!
    const bottom=newGenerationNode('image-reference',{x:0,y:300}), top=newGenerationNode('image-reference',{x:0,y:0})
    project.nodes.push(bottom,top); const before=structuredClone(project)
    const connected=connectGenerationNodes(project,[bottom.id,top.id,top.id],generator.id)
    expect(project).toEqual(before); expect(connected.project.nodes).toEqual(project.nodes)
    expect(connected.project.edges.slice(-2).map(edge=>[edge.source,edge.role])).toEqual([[top.id,'first-frame'],[bottom.id,'last-frame']])
    expect(connected.added).toBe(2)
    const repeated=connectGenerationNodes(connected.project,[bottom.id,top.id],generator.id)
    expect(repeated.project).toBe(connected.project); expect(repeated).toMatchObject({added:0,skipped:2})
  })
  it('rejects incompatible selections and cycles without committing a partial batch', () => {
    const project=createGenerationProject(), generator=project.nodes.find(node=>node.kind==='h3-generate')!, output=project.nodes.find(node=>node.kind==='output')!
    const image=newGenerationNode('image-reference',{x:0,y:0}), video=newGenerationNode('video-reference',{x:0,y:300})
    project.nodes.push(image,video); const before=structuredClone(project)
    expect(()=>connectGenerationNodes(project,[image.id,video.id],generator.id)).toThrow('首尾帧模式')
    expect(()=>connectGenerationNodes(project,[image.id,output.id],generator.id)).toThrow('循环')
    expect(()=>planGenerationConnections(project,[image.id,generator.id],generator.id)).toThrow('选区以外')
    expect(project).toEqual(before)
  })
  it('checks total reference capacity including existing inputs before connecting a batch', () => {
    const project=createGenerationProject(), generator=project.nodes.find(node=>node.kind==='h3-generate')!
    generator.variant='ref2va'
    const images=Array.from({length:10},(_,index)=>newGenerationNode('image-reference',{x:0,y:index*10}))
    project.nodes.push(...images)
    const first=connectGenerationNodes(project,images.slice(0,8).map(node=>node.id),generator.id).project, before=structuredClone(first)
    expect(()=>connectGenerationNodes(first,images.slice(8).map(node=>node.id),generator.id)).toThrow('最多连接')
    expect(first).toEqual(before)
    expect(connectGenerationNodes(first,[images[0].id,images[8].id],generator.id)).toMatchObject({added:1,skipped:1})
    const material=crypto.randomUUID()
    for (const node of images.slice(0,2)) if ('assetId' in node) node.assetId=material
    expect(()=>connectGenerationNodes(project,images.slice(0,2).map(node=>node.id),generator.id)).toThrow('重复素材')
  })
  it('allocates receiving frame slots and reuses plain images independently in other tasks', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.prompt = 'test'
    const images = Array.from({length:3}, () => ({ ...newGenerationNode('image-reference', {x:0,y:0}), assetId:crypto.randomUUID() }))
    const other = { ...generator, id:crypto.randomUUID() }, full = { ...generator, id:crypto.randomUUID(), variant:'ref2va' as const }
    project.nodes.push(...images, other, full)
    const connect = (sourceId: string, targetId: string) => {
      const role = newConnectionRole(project, sourceId, targetId)
      expect(connectionError(project, sourceId, targetId, role)).toBeUndefined()
      project.edges.push({id:crypto.randomUUID(),source:sourceId,target:targetId,role})
    }
    connect(images[0].id, generator.id); connect(images[1].id, generator.id)
    expect(connectionError(project, images[2].id, generator.id)).toContain('已有图片')
    connect(images[1].id, other.id); connect(images[1].id, full.id)
    const compile = (id:string) => compileH3Project(project, id, assetId => ({id:assetId,kind:'image'} as Asset)).references
    expect(compile(generator.id).map(ref=>ref.role)).toEqual(['first-frame','last-frame'])
    expect(compile(other.id)).toEqual([{kind:'image',assetId:images[1].assetId,role:'first-frame'}])
    expect(compile(full.id)).toEqual([{kind:'image',assetId:images[1].assetId,role:'reference'}])
    expect(generationProjectSchema.parse(project).nodes.filter(node=>node.kind==='image-reference').every(node=>!('role' in node))).toBe(true)
  })

  it('reads legacy material purposes for existing edges but never inherits them in a new task', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.prompt = 'legacy'
    const image = { ...newGenerationNode('image-reference', {x:0,y:0}), kind:'image-reference' as const, assetId:crypto.randomUUID(), role:'last-frame' as const }
    project.nodes.push(image); project.edges.push({id:crypto.randomUUID(),source:image.id,target:generator.id})
    expect(compileH3Project(project, generator.id, id=>({id,kind:'image'} as Asset)).references[0].role).toBe('last-frame')
    const next = { ...generator, id:crypto.randomUUID() }; project.nodes.push(next)
    expect(newConnectionRole(project, image.id, next.id)).toBe('first-frame')
    expect(duplicateGenerationBranch(project, image.id).project.nodes.at(-1)).not.toHaveProperty('role')
    delete (image as {role?:string}).role
    expect(() => compileH3Project(project, generator.id, id=>({id,kind:'image'} as Asset))).toThrow('首尾帧模式')
  })

  it('switches H3 capabilities and assigns frame slots without modifying shared source nodes', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.variant = 'ref2va'
    const images = [newGenerationNode('image-reference', {x:0,y:0}), newGenerationNode('image-reference', {x:0,y:200})]
    project.nodes.push(...images)
    project.edges.push(...images.map(image => ({id:crypto.randomUUID(),source:image.id,target:generator.id})))
    const before = structuredClone(project), changed = changeGenerationCapability(project, generator.id, 'fl2va')
    expect(project).toEqual(before)
    expect(changed.nodes.filter(node => node.kind === 'image-reference')).toEqual(images)
    expect(changed.edges.filter(edge => images.some(image => edge.source === image.id)).map(edge => edge.role)).toEqual(['first-frame','last-frame'])
    const full = changeGenerationCapability(changed, generator.id, 'ref2va')
    expect(full.edges.filter(edge => images.some(image => edge.source === image.id)).every(edge => edge.role === 'reference')).toBe(true)
    const video=newGenerationNode('video-reference',{x:0,y:400});full.nodes.push(video);full.edges.push({id:crypto.randomUUID(),source:video.id,target:generator.id})
    expect(() => changeGenerationCapability(full, generator.id, 'fl2va')).toThrow('先断开')
  })

  it('restores an immutable resolved version without rewriting shared sources or result selection', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    generator.resolution = '1024p'; generator.prompt = 'original'; generator.resultJobId = crypto.randomUUID()
    const reference = newGenerationNode('image-reference', { x: 0, y: 0 })
    if (reference.kind !== 'image-reference') throw Error('fixture')
    reference.assetId = crypto.randomUUID()
    project.nodes.push(reference); project.edges.push({ id: crypto.randomUUID(), source: reference.id, target: generator.id, role: 'first-frame' })
    const asset = { id: reference.assetId, kind: 'image', name: 'source' } as Asset
    const input = compileH3Project(project, generator.id, () => asset)
    expect(input.references[0].role).toBe('first-frame')
    reference.assetId = crypto.randomUUID(); generator.prompt = 'new draft'; generator.resolution = '512p'
    const before = structuredClone(project), restored = restoreGenerationInput(project, generator.id, input)
    expect(project).toEqual(before)
    expect(restored.nodes.find(node => node.id === reference.id)).toEqual(reference)
    expect(restored.nodes.filter(node => node.kind === 'image-reference').every(node => !('role' in node))).toBe(true)
    expect(restored.edges.find(edge => edge.target === generator.id)?.role).toBe('first-frame')
    expect(compileH3Project(restored, generator.id, id => ({ ...asset, id }))).toEqual(input)
    expect(restored.nodes.find(node => node.id === generator.id)?.resultJobId).toBe(generator.resultJobId)
    expect(duplicateGenerationBranch(project, generator.id).project.nodes.at(-1)?.resultJobId).toBeUndefined()
    reference.assetId = null
    expect(() => compileH3Project(project, generator.id, () => asset)).toThrow('没有素材')
  })
  it('retains legacy prompt/output projects and supports inline generation without an output node', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    const prompt = project.nodes.find(node => node.kind === 'prompt')!
    prompt.text = '保持人物一致'
    expect(compileH3Project(project, generator.id, () => { throw Error('unexpected asset') }).prompt).toBe(prompt.text)
    generator.prompt = '固定镜头'
    project.nodes = project.nodes.filter(node => node.kind !== 'output')
    project.edges = project.edges.filter(edge => edge.source !== generator.id)
    expect(compileH3Project(project, generator.id, () => { throw Error('unexpected asset') }).prompt).toBe('保持人物一致\n\n固定镜头')
    project.nodes = [generator]; project.edges = []
    expect(compileH3Project(project, generator.id, () => { throw Error('unexpected asset') }).prompt).toBe('固定镜头')
  })
  it('preserves independent variants and shares input connections without mutating the original', () => {
    const project = createGenerationProject(), before = structuredClone(project), generator = project.nodes.find(node => node.kind === 'h3-generate')!
    const duplicate = duplicateGenerationBranch(project, generator.id)
    expect(project).toEqual(before)
    expect(duplicate.project.edges.filter(edge => edge.target === duplicate.nodeId).map(edge => edge.source)).toEqual(project.edges.filter(edge => edge.target === generator.id).map(edge => edge.source))
    const copy = duplicate.project.nodes.find(node => node.id === duplicate.nodeId)!
    copy.position.x += 100
    expect(project).toEqual(before)
  })
  it('rejects reverse cycles, invalid target kinds and duplicate references', () => {
    const project = createGenerationProject(), generator = project.nodes.find(node => node.kind === 'h3-generate')!, result = project.nodes.find(node => node.kind === 'output')!, prompt = project.nodes.find(node => node.kind === 'prompt')!
    expect(connectionError(project, result.id, generator.id)).toBe('连接不能形成循环')
    expect(connectionError(project, generator.id, prompt.id)).toBe('请连接到视频生成节点')
    expect(connectionError(project, prompt.id, generator.id)).toBe('这两个节点已经连接')
    project.edges.push({ id: crypto.randomUUID(), source: result.id, target: generator.id })
    expect(() => compileH3Project(project, generator.id, () => { throw Error('asset') })).toThrow('循环')
  })
  it('resolves completed upstream media once and rejects missing or incompatible results', () => {
    const project = createGenerationProject(), upstream = project.nodes.find(node => node.kind === 'h3-generate')!, next = newGenerationNode('h3-generate', { x: 900, y: 100 })
    if (next.kind !== 'h3-generate') throw Error('fixture')
    next.prompt = '从上一段视频继续'
    project.nodes.push(next); project.edges.push({ id: crypto.randomUUID(), source: upstream.id, target: next.id })
    const asset: Asset = { id: crypto.randomUUID(), kind: 'video', name: 'local-result.mp4', createdAt: new Date().toISOString(), bytes: 100, width: 1280, height: 720, durationMs: 6000, url: 'too-asset://media/test', thumbnail: '', source: 'generated' }
    expect(() => compileH3Project(project, next.id, () => asset)).toThrow('上游节点还没有')
    const input = compileH3Project(project, next.id, () => asset, id => id === upstream.id ? asset : undefined)
    const originalId = asset.id
    asset.id = crypto.randomUUID()
    expect(input.references).toEqual([{ kind: 'video', assetId: originalId }])
    next.variant = 'fl2va'
    expect(() => compileH3Project(project, next.id, () => asset, () => asset)).toThrow('首尾帧模式只接受')
  })
  it('supports an empty saved canvas and keeps bounded node positions', () => {
    const project = createGenerationProject(); project.nodes = []; project.edges = []
    expect(generationProjectSchema.parse(project)).toEqual(project)
    expect(newGenerationNode('prompt', { x: 90000, y: -90000 }).position).toEqual({ x: 50000, y: -50000 })
  })
})
