import { WorkspaceHeader } from './ui/workspace-header.tsx'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { BaseEdge, getBezierPath, Background, Handle, NodeToolbar, Panel, Position, ReactFlow, ReactFlowProvider, SelectionMode, useReactFlow, useViewport, type Connection, type Edge, type EdgeChange, type EdgeProps, type Node, type NodeChange, type NodeProps } from '@xyflow/react'
import { ArrowUp, ArrowUpRight, AudioLines, Check, Copy, CopyPlus, Film, FolderInput, Hand, CircleHelp, Image, Link2, Maximize2, Minus, MousePointer2, Play, Plus, Redo2, Scan, Settings2, SlidersHorizontal, Square, Trash2, Type, Undo2, Unlink, Video, Workflow, X } from 'lucide-react'
import { type Asset, type Command, type GenerationJob, type GenerationNode, type GenerationProject, type GenerationProjectRecord, type H3RuntimeStatus } from '../../../../packages/contracts/index.ts'
import { compileH3Project, createGenerationProject, orderedGenerationInputs, generationOutputJob } from '../../../../packages/generation/project.ts'
import { changeGenerationCapability, connectGenerationNodes, connectionError, duplicateGenerationBranch, newConnectionRole, newGenerationNode, planGenerationConnections, referenceRole, restoreGenerationInput } from '../../../../packages/generation/graph.ts'
import { useGenerationSave } from './use-generation-project.ts'
import { Select } from './ui/select.tsx'
import { Modal } from './ui/dialog.tsx'
import { AssetPicker, type AssetChoice } from './asset-picker.tsx'
import { MediaViewer } from './ui/media-viewer.tsx'
import { GenerationCapability, GenerationControls, GenerationParameters } from './ui/generation-parameters.tsx'
import { CanvasBatchConnections } from './canvas-batch-connections.tsx'
import { friendlyAssetName } from './asset-name.ts'
import { AiAssist, draftPrompt } from './ai-assist.tsx'

type Request = (command: Command, message?: string) => Promise<unknown>
type Props = { records: GenerationProjectRecord[]; assets: Asset[]; jobs: GenerationJob[]; runtime: H3RuntimeStatus; request: Request; pending: boolean; active: boolean; blocked: boolean; onSettings(): void; onEdit(asset: Asset): void; /** The same 用在… actions as the app's own viewer. */ onWallpaper?(asset: Asset): Promise<unknown>; onTuling?(asset: Asset): Promise<unknown>; onTeach?(asset: Asset): void; /** Show this project (e.g. one a character just created); nonce re-opens the same id. */ open?: { id: string; nonce: number } }
const labels: Record<GenerationNode['kind'], string> = { prompt: '文字输入', 'image-reference': '图片', 'video-reference': '视频', 'audio-reference': '音频', 'h3-generate': '视频生成', output: '生成结果' }
const icons = { prompt: Type, 'image-reference': Image, 'video-reference': Video, 'audio-reference': AudioLines, 'h3-generate': Film, output: Video }
const terminal = new Set<GenerationJob['state']>(['succeeded', 'cancelled', 'failed'])
type FlowData = { node: GenerationNode; asset?: Asset; job?: GenerationJob; references: number; title: string; resultLabel: string; rename(value?: string): void; renameStart(): void; multiSelected: boolean; tools: ReactNode; composer: ReactNode; copyDiagnostics(): void }
type FlowNode = Node<FlowData, 'media'>

/** Keep the attached input usable when a node is near the viewport boundary. */
function FloatingComposer({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null), viewport = useViewport()
  useLayoutEffect(() => {
    const element = ref.current, surface = element?.closest('.react-flow')
    if (!element || !surface) return
    function place() {
      if (!element || !surface) return
      const bounds = surface.getBoundingClientRect()
      element.style.maxHeight = `${Math.max(160, bounds.height - 132)}px`
      element.style.translate = ''
      const box = element.getBoundingClientRect()
      const x = Math.max(bounds.left + 12, Math.min(box.left, bounds.right - box.width - 12)) - box.left
      const left = box.left + x
      const toolTops = [...surface.querySelectorAll('.canvas-toolbar,.canvas-view-tools')].map(tool => tool.getBoundingClientRect()).filter(tool => tool.right > left && tool.left < left + box.width).map(tool => tool.top - 10)
      const bottom = Math.min(bounds.bottom - 32, ...toolTops)
      const y = Math.max(bounds.top + 56, Math.min(box.top, bottom - box.height)) - box.top
      element.style.translate = `${x}px ${y}px`
    }
    place()
    const observer = new ResizeObserver(place)
    observer.observe(element); observer.observe(surface)
    return () => observer.disconnect()
  }, [children, viewport])
  return <div ref={ref} className="canvas-composer-position">{children}</div>
}

function MediaNode({ data, selected }: NodeProps<FlowNode>) {
  const { node, asset, job } = data, Icon = icons[node.kind]
  const [playing, setPlaying] = useState(false), [renaming, setRenaming] = useState(false)
  useEffect(()=>{if(!selected)setRenaming(false)},[selected])
  const [failedAsset, setFailedAsset] = useState('')
  function mediaError() { setFailedAsset(asset?.id || ''); console.error('画布素材预览失败', { assetId: asset?.id, nodeId: node.id }) }
  const working = job && !terminal.has(job.state)
  return <article className={`generation-node generation-node-${node.kind} ${selected ? 'selected' : ''} ${data.multiSelected ? 'in-multi-select' : ''}`} aria-label={data.title}>
    <NodeToolbar isVisible={selected && !data.multiSelected} position={Position.Top} offset={8} className="canvas-node-tools nodrag nopan" onClick={event => event.stopPropagation()}>{data.tools}</NodeToolbar>
    <header><Icon size={13}/>{renaming && selected && !data.multiSelected ? <input autoFocus className="nodrag nopan canvas-node-name" aria-label="节点名称" value={data.title} maxLength={120} onFocus={data.renameStart} onChange={event => data.rename(event.target.value)} onBlur={event=>{data.rename(event.target.value.trim() || undefined);setRenaming(false)}} onKeyDown={event => {event.stopPropagation();if(event.key==='Enter'){event.preventDefault();data.rename(event.currentTarget.value.trim() || undefined);setRenaming(false)}}}/> : <span role="button" tabIndex={0} aria-label={`重命名节点：${data.title}`} title="双击重命名，拖动移动节点" onDoubleClick={event=>{event.stopPropagation();setRenaming(true)}} onKeyDown={event=>{if(event.key==='Enter'){event.stopPropagation();setRenaming(true)}}}>{data.title}</span>}</header>
    <div className="canvas-node-body">
      {(node.kind === 'h3-generate' || node.kind === 'output') && <Handle type="target" position={Position.Left} aria-label={`连接到${labels[node.kind]}`} title="拖入参考素材"/>}
      {node.kind === 'prompt' ? <div className="canvas-text-content">{node.text || <span>描述人物、动作和镜头</span>}</div>
        : asset ? <div className="canvas-media" style={{aspectRatio:asset.width && asset.height ? `${asset.width} / ${asset.height}` : '16/9'}}>{failedAsset === asset.id ? <div className="canvas-media-empty"><span>素材预览失败</span><button className="nodrag" onClick={data.copyDiagnostics}><Copy size={12}/>复制诊断</button></div> : playing && asset.kind !== 'image' ? <video className="nodrag" src={asset.url} controls autoPlay playsInline onEnded={() => setPlaying(false)} onError={mediaError}/> : <><img src={asset.thumbnail} alt={data.title} loading="lazy" draggable={false} onError={mediaError}/>{asset.kind !== 'image' && <button className="canvas-media-play nodrag" aria-label="播放素材预览" onClick={() => setPlaying(true)}><Play size={20}/></button>}</>}{asset.durationMs && <span className="canvas-media-time">{(asset.durationMs / 1000).toFixed(1)}s</span>}</div>
          : <div className="canvas-media-empty"><Icon size={26}/><span>{node.kind.includes('reference') ? '选择本地素材' : working ? job.stage : '未生成'}</span></div>}
      {working && <progress className="canvas-node-progress" aria-label={job.stage} max={1} value={job.progress}/>}
      <Handle type="source" position={Position.Right} aria-label={`从${labels[node.kind]}连线`} title="拉线连接，或拖到空白处继续生成"><Plus size={12}/></Handle>
    </div>
    {(node.kind === 'h3-generate' || node.kind === 'output') && <footer><span title={working ? job.stage : data.resultLabel}>{working ? `${Math.round(job.progress * 100)}% · ${job.stage}` : job?.state === 'failed' ? '生成失败' : data.resultLabel}</span>{node.kind === 'h3-generate' && data.references > 0 && <span title="当前连接的参考数量">{data.references} 个参考</span>}{job?.state === 'failed' && <button className="nodrag" aria-label="复制生成失败诊断" onClick={data.copyDiagnostics}><Copy size={12}/></button>}</footer>}
    <NodeToolbar isVisible={selected && Boolean(data.composer)} position={Position.Bottom} offset={12} className="canvas-composer-toolbar nodrag nopan nowheel" onClick={event => event.stopPropagation()} onKeyDown={event => { if ((event.target as HTMLElement).closest('input,textarea,select')) event.stopPropagation() }}><FloatingComposer>{data.composer}</FloatingComposer></NodeToolbar>
  </article>
}
const nodeTypes = { media: MediaNode }
// React Flow anchors to the edge of the 26 px hit box. Draw to its visible center.
function MediaReferenceEdge(props: EdgeProps) {
  const [path] = getBezierPath({...props, sourceX:props.sourceX - 13, targetX:props.targetX + 13})
  return <BaseEdge id={props.id} path={path} markerEnd={props.markerEnd} style={props.style} interactionWidth={20}/>
}
const edgeTypes = { 'media-reference': MediaReferenceEdge }
function ViewTools({ onFit }: { onFit(): void }) {
  const { zoomIn, zoomOut } = useReactFlow(), { zoom } = useViewport()
  return <div className="canvas-view-tools"><button aria-label="缩小画布" onClick={() => void zoomOut()}><Minus size={14}/></button><output>{Math.round(zoom * 100)}%</output><button aria-label="放大画布" onClick={() => void zoomIn()}><Plus size={14}/></button><i/><button aria-label="适应全部节点" onClick={onFit}><Scan size={14}/></button></div>
}
function GenerationCanvasInner({ records, assets, jobs, runtime, request, pending, active, blocked, onSettings, onEdit, onWallpaper, onTuling, onTeach, open }: Props) {
  const [project, setProject] = useState<GenerationProject>(() => structuredClone(records.find(r => r.project.id === open?.id)?.project || records[0]?.project || createGenerationProject()))
  const opened = useRef(open?.nonce)
  useEffect(() => { if (!open || opened.current === open.nonce) return; const record = records.find(r => r.project.id === open.id); if (record) { opened.current = open.nonce; setProject(structuredClone(record.project)) } }, [open?.nonce, records])  // eslint-disable-line react-hooks/exhaustive-deps
  // React Flow requires measured dimensions on controlled nodes. Dropping them on
  // a render hides every node and removes its edges until the next measurement.
  // Keep view measurements separate from the project so they never trigger saves.
  const [measurements, setMeasurements] = useState<Record<string, { width: number; height: number }>>({})
  const [selectedIds, setSelectedIds] = useState<string[]>(() => project.nodes.filter(node => node.kind === 'h3-generate').slice(0, 1).map(node => node.id))
  const [selectedEdge, setSelectedEdge] = useState(''), [hand, setHand] = useState(false), [lines, setLines] = useState(true), [help, setHelp] = useState(false)
  const [capabilityError, setCapabilityError] = useState('')
  const [message, setMessage] = useState('')
  const [menu, setMenu] = useState<{ x: number; y: number; position: { x: number; y: number }; source?: string }>()
  const [picker, setPicker] = useState<{ nodeId: string; role?: 'reference' | 'first-frame' | 'last-frame'; kind?: Asset['kind'] }>(), [parameters, setParameters] = useState(''), [preview, setPreview] = useState<{ asset: Asset; nodeId: string }>()
  const [deleteIds, setDeleteIds] = useState<string[]>(), [deleting, setDeleting] = useState(false), [submitting, setSubmitting] = useState('')
  const modalOpen = Boolean(picker || parameters || preview || deleteIds || help), interactionBlocked = blocked || modalOpen
  const [history, setHistory] = useState<GenerationProject[]>([]), [future, setFuture] = useState<GenerationProject[]>([])
  const stage = useRef<HTMLDivElement>(null), latest = useRef(project)
  latest.current = project
  const save = useGenerationSave(project), flow = useReactFlow<FlowNode>()
  const projectJobs = jobs.filter(job => job.projectId === project.id)
  const successfulNotice = /^(已(添加|创建|新建|连接|断开|恢复|撤销|重做)|生成能力已切换|节点显示|变体已创建|所选 \d+ 个节点均已连接)/.test(message)
  useEffect(() => { if (!message || !successfulNotice) return; const timer = setTimeout(() => setMessage(''), 4500); return () => clearTimeout(timer) }, [message, successfulNotice])
  const nodeBusy = (id: string) => submitting === id || projectJobs.some(job => job.nodeId === id && !terminal.has(job.state))
  useEffect(() => {
    if (!deleting || !deleteIds || projectJobs.some(job => deleteIds.includes(job.nodeId) && !terminal.has(job.state))) return
    removeNow(deleteIds); setDeleteIds(undefined); setDeleting(false)
  }, [deleting, jobs])
  const owner = (node: GenerationNode) => node.kind === 'output' ? project.edges.find(edge => edge.target === node.id)?.source : node.id
  const output = (node: GenerationNode, asReference = false) => {
    if ('assetId' in node) return assets.find(asset => asset.id === node.assetId)
    const job = generationOutputJob(projectJobs, owner(node), asReference ? undefined : node.resultJobId)
    return assets.find(asset => asset.id === job?.outputAssetId)
  }
  const remember = useCallback(() => { setHistory(items => [...items.slice(-49), structuredClone(latest.current)]); setFuture([]) }, [])
  /** R039 说需求，AI 帮你写: what each prompt said before the last AI write (its 撤销; the canvas undo works too). */
  const promptBefore = useRef(new Map<string, string>())
  const mutate = useCallback((update: (value: GenerationProject) => GenerationProject, undoable = true) => { if (undoable) remember(); setProject(current => update(current)) }, [remember])
  const changeNode = (node: GenerationNode) => mutate(value => ({ ...value, nodes: value.nodes.map(item => item.id === node.id ? node : item) }), false)
  function undo(redo = false) {
    if (projectJobs.some(job => !terminal.has(job.state))) { setMessage('当前任务执行期间不能撤销输入；完成或取消后继续'); return }
    const stack = redo ? future : history
    if (!stack.length) return
    const next = stack.at(-1)!
    if (redo) { setFuture(stack.slice(0, -1)); setHistory(items => [...items, structuredClone(project)]) }
    else { setHistory(stack.slice(0, -1)); setFuture(items => [...items, structuredClone(project)]) }
    setProject(structuredClone(next)); setSelectedIds([]); setSelectedEdge(''); setMessage(redo ? '已重做' : '已撤销')
  }
  async function choose(next: GenerationProject) {
    if (next.id === latest.current.id) return
    try { await save.flush(); setProject(structuredClone(next)); setMeasurements({}); setSelectedIds(next.nodes.filter(node => node.kind === 'h3-generate').slice(0, 1).map(node => node.id)); setSelectedEdge(''); setHistory([]); setFuture([]); setMenu(undefined) }
    catch { setMessage('当前项目保存失败，请先重试保存') }
  }
  function add(kind: GenerationNode['kind'], position: { x: number; y: number }, source?: string) {
    if (project.nodes.length >= 64 || source && project.edges.length >= 128) { setMessage('当前画布已达到节点或连线数量上限'); return }
    const node = newGenerationNode(kind, position)
    const role = source ? newConnectionRole({ ...project, nodes: [...project.nodes, node] }, source, node.id) : undefined
    mutate(value => ({ ...value, nodes: [...value.nodes, node], edges: source ? [...value.edges, { id: crypto.randomUUID(), source, target: node.id, ...(role ? { role } : {}) }] : value.edges }))
    setSelectedIds([node.id]); setMenu(undefined); setMessage(source ? '已创建下游节点，参考输入已连接' : `已添加${labels[kind]}`)
  }
  function batchCheck(targetId: string) {
    if (nodeBusy(targetId)) return '生成中的输入已锁定，请等待完成或取消任务'
    try { planGenerationConnections(project, selectedIds, targetId); return undefined }
    catch (error) { return error instanceof Error ? error.message : String(error) }
  }
  function batchConnect(targetId: string) {
    if (nodeBusy(targetId)) throw new Error('生成中的输入已锁定，请等待完成或取消任务')
    const result = connectGenerationNodes(project, selectedIds, targetId)
    if (result.added) mutate(() => result.project)
    setSelectedIds([targetId]); setSelectedEdge('')
    setMessage(result.added ? `已连接 ${result.added} 个节点${result.skipped ? ` · 跳过 ${result.skipped} 个已有连接` : ''} · 可一次撤销` : `所选 ${result.skipped} 个节点均已连接，无需新增`)
  }
  function batchCreate(position: {x:number;y:number}) {
    if (project.nodes.length >= 64) throw new Error('画布已达到 64 个节点上限')
    const node = newGenerationNode('h3-generate', position)
    const result = connectGenerationNodes({ ...project, nodes:[...project.nodes,node] }, selectedIds, node.id)
    mutate(() => result.project); setSelectedIds([node.id]); setSelectedEdge('')
    setMessage(`已新建视频生成，连接 ${result.added} 个输入 · 可一次撤销`)
  }
  function connect(connection: Connection) {
    if (nodeBusy(connection.target)) { setMessage('生成中的输入已锁定'); return }
    const role = newConnectionRole(project, connection.source, connection.target)
    const reason = connectionError(project, connection.source, connection.target, role)
    if (reason) { setMessage(reason); return }
    if (project.edges.length >= 128) { setMessage('当前画布已达到连线数量上限'); return }
    mutate(value => ({ ...value, edges: [...value.edges, { id: crypto.randomUUID(), source: connection.source, target: connection.target, ...(role ? { role } : {}) }] }))
    setSelectedIds([connection.target]); setMessage('已连接 · 参考输入已同步')
  }
  function disconnect(id: string) { const edge = project.edges.find(edge => edge.id === id); if (edge && nodeBusy(edge.target)) { setMessage('生成中的引用已锁定'); return }; mutate(value => ({ ...value, edges: value.edges.filter(edge => edge.id !== id) })); setSelectedEdge(''); setMessage('已断开引用 · 可撤销') }
  function removeNow(ids: string[]) { mutate(value => ({ ...value, nodes: value.nodes.filter(node => !ids.includes(node.id)), edges: value.edges.filter(edge => !ids.includes(edge.source) && !ids.includes(edge.target)) })); setSelectedIds([]); setSelectedEdge('') }
  function remove(ids = selectedIds) {
    if (project.edges.some(edge => ids.includes(edge.source) && !ids.includes(edge.target) && nodeBusy(edge.target))) { setMessage('这个节点正被其他生成任务引用，请先取消相关任务'); return }
    if (ids.some(nodeBusy)) { setDeleteIds(ids); return }; removeNow(ids)
  }
  function changeNodes(changes: NodeChange<FlowNode>[]) {
    const dimensions = changes.filter(change => change.type === 'dimensions')
    if (dimensions.length) setMeasurements(current => {
      let next = current
      for (const change of dimensions) {
        const size = change.dimensions, previous = current[change.id]
        if (!size || size.width <= 0 || size.height <= 0 || (previous?.width === size.width && previous.height === size.height)) continue
        if (next === current) next = { ...current }
        next[change.id] = size
      }
      return next
    })
    const selections = changes.filter(change => change.type === 'select')
    if (selections.length) setSelectedIds(current => { const ids = new Set(current); for (const change of selections) change.selected ? ids.add(change.id) : ids.delete(change.id); return [...ids] })
    const removed = changes.filter(change => change.type === 'remove').map(change => change.id)
    if (removed.length) { remove(removed); return }
    const positions = new Map<string, { x: number; y: number }>()
    for (const change of changes) if (change.type === 'position' && change.position) positions.set(change.id, change.position)
    if (positions.size) mutate(value => ({ ...value, nodes: value.nodes.map(node => positions.has(node.id) ? { ...node, position: { x: Math.max(-50000, Math.min(50000, positions.get(node.id)!.x)), y: Math.max(-50000, Math.min(50000, positions.get(node.id)!.y)) } } : node) }), false)
  }
  function changeEdges(changes: EdgeChange<Edge>[]) {
    const removed = new Set(changes.filter(change => change.type === 'remove').map(change => change.id))
    if (project.edges.some(edge => removed.has(edge.id))) mutate(value => ({ ...value, edges: value.edges.filter(edge => !removed.has(edge.id) || nodeBusy(edge.target) || nodeBusy(edge.source)) }))
  }
  function openMenu(client: { x: number; y: number }, source?: string) {
    const box = stage.current!.getBoundingClientRect()
    setMenu({ x: Math.max(12, Math.min(box.width - 210, client.x - box.x)), y: Math.max(48, Math.min(box.height - 260, client.y - box.y)), position: flow.screenToFlowPosition(client), source })
  }
  function branch(id: string) {
    if (project.nodes.length >= 64 || project.edges.length + project.edges.filter(edge => edge.target === id).length > 128) { setMessage('画布已达到数量上限'); return }
    const copy = duplicateGenerationBranch(project, id)
    mutate(() => copy.project); setSelectedIds([copy.nodeId]); setMessage('变体已创建，保留原有输入。可修改描述后生成。')
  }
  async function generate(node: Extract<GenerationNode, { kind: 'h3-generate' }>) {
    if (nodeBusy(node.id)) return
    setSubmitting(node.id)
    try { await save.flush(); await request({ type: 'generation.start', project: latest.current, nodeId: node.id }, 'H3 任务已加入本地队列'); mutate(value => ({...value,nodes:value.nodes.map(item=>item.id===node.id?{...item,resultJobId:undefined}:item)}),false) } catch { /* The shared request records and shows the failure. */ }
    finally { setSubmitting('') }
  }
  function pickAsset(choice: AssetChoice) {
    if (!picker) return
    const node = project.nodes.find(item => item.id === picker.nodeId)
    if (!node || nodeBusy(node.id)) return
    if ('assetId' in node) { remember(); changeNode({ ...node, assetId: choice.asset.id }); setPicker(undefined); return }
    if (node.kind !== 'h3-generate') return
    const source = choice.nodeId && project.nodes.find(item => item.id === choice.nodeId)
    // A selected slot replaces that slot's edge, never the shared source asset.
    const role = picker.role || 'reference'
    const retained = project.edges.filter(edge => edge.target !== node.id || role === 'reference' || referenceRole(project, edge) !== role)
    const refNode = source || { ...newGenerationNode(`${choice.asset.kind}-reference`, { x: node.position.x - 310, y: node.position.y + project.edges.filter(edge => edge.target === node.id).length * 170 }), assetId: choice.asset.id } as GenerationNode
    const error = connectionError({ ...project, nodes: source ? project.nodes : [...project.nodes, refNode], edges: retained }, refNode.id, node.id, choice.asset.kind === 'image' ? role : undefined)
    if (error) throw new Error(error)
    if (retained.some(edge => { const existing=project.nodes.find(item=>item.id===edge.source); return edge.target===node.id && existing && output(existing, true)?.id===choice.asset.id && (choice.asset.kind!=='image' || referenceRole(project, edge)===role) })) throw new Error('这个素材已经作为相同用途的参考')
    if (retained.length >= 128 || !source && project.nodes.length >= 64) throw new Error('画布已达到数量上限')
    mutate(value => ({ ...value, nodes: source ? value.nodes : [...value.nodes, refNode], edges: [...retained, { id: crypto.randomUUID(), source: refNode.id, target: node.id, ...(choice.asset.kind === 'image' ? { role } : {}) }] }))
    setPicker(undefined); setMessage('参考已添加，连线与输入已同步')
  }
  function setReferenceRole(id: string, role: 'reference' | 'first-frame' | 'last-frame') {
    const edge = project.edges.find(item => item.id === id)
    if (!edge || nodeBusy(edge.target)) return
    const roleOf = (item: typeof edge) => referenceRole(project, item)
    const previous = roleOf(edge)
    mutate(value => ({ ...value, edges: value.edges.map(item => item.id === id ? { ...item, role } : item.target === edge.target && role !== 'reference' && roleOf(item) === role ? { ...item, role: previous } : item) }))
  }
  function inputStatus(node: GenerationNode) {
    if (node.kind !== 'h3-generate') return ''
    try {
      const input = compileH3Project(project, node.id, id => { const asset = assets.find(item => item.id === id); if (!asset) throw new Error('参考素材已不可用'); return asset }, id => { const latestJob = projectJobs.find(job => job.nodeId === id && job.state === 'succeeded'); return assets.find(item => item.id === latestJob?.outputAssetId) })
      const previous = projectJobs.find(job => job.nodeId === node.id && job.state === 'succeeded')?.input
      return previous && JSON.stringify(previous) !== JSON.stringify(input) ? '输入已修改，重新生成后更新结果' : ''
    } catch (error) { return error instanceof Error ? error.message : String(error) }
  }
  function canPickNode(node: GenerationNode) {
    if (!picker || node.id === picker.nodeId) return false
    const target = project.nodes.find(item => item.id === picker.nodeId)
    if (target && 'assetId' in target) return true
    const edges = project.edges.filter(edge => edge.target !== picker.nodeId || !picker.role || picker.role === 'reference' || referenceRole(project, edge) !== picker.role)
    return !connectionError({ ...project, edges }, node.id, picker.nodeId, picker.role)
  }
  function refs(node: GenerationNode, addTools?: ReactNode) {
    const inputs = orderedGenerationInputs(project, node.id)
    const counts = { image: 0, video: 0 }
    return <div className="canvas-references">{inputs.map(({edge, source}) => {
      const asset = output(source, true), Icon = icons[source.kind]
      const fullReference = node.kind === 'h3-generate' && node.variant === 'ref2va'
      const imageSource = source.kind === 'image-reference'
      const indexedLabel = fullReference && imageSource ? `图片 ${++counts.image}` : fullReference && ['video-reference', 'h3-generate', 'output'].includes(source.kind) ? `视频 ${++counts.video}` : undefined
      return <div className="canvas-reference" key={edge.id}><button title={asset ? friendlyAssetName(asset) : labels[source.kind]} aria-label={`查看${labels[source.kind]}`} onClick={() => { if (asset) setPreview({ asset, nodeId: source.id }); else setSelectedIds([source.id]) }}>{asset ? <img src={asset.thumbnail} alt=""/> : <Icon size={16}/>}<span>{indexedLabel || (source.kind === 'prompt' ? '动作描述' : imageSource && node.kind === 'h3-generate' ? (node.kind === 'h3-generate' && node.variant === 'ref2va' ? '参考图' : { reference: '参考图', 'first-frame': '首帧', 'last-frame': '尾帧' }[referenceRole(project, edge)]) : labels[source.kind])}</span></button><button disabled={nodeBusy(node.id)} aria-label={`断开${labels[source.kind]}的引用`} onClick={() => disconnect(edge.id)}><X size={12}/></button>{imageSource && node.kind === 'h3-generate' && node.variant === 'fl2va' && <Select aria-label="输入位置" disabled={nodeBusy(node.id)} value={referenceRole(project, edge)} onChange={event => setReferenceRole(edge.id, event.target.value as 'reference' | 'first-frame' | 'last-frame')}><option value="first-frame">首帧</option><option value="last-frame">尾帧</option></Select>}</div>
    })}{addTools}{!inputs.length && !addTools && <span className="reference-empty">可添加参考，或直接描述画面</span>}</div>
  }
  function changeCapability(nodeId: string, variant: 'fl2va' | 'ref2va') {
    if (nodeBusy(nodeId)) return
    try { const next = changeGenerationCapability(project, nodeId, variant); mutate(() => next); setCapabilityError(''); setMessage('生成能力已切换，当前节点的参考用途已同步') }
    catch (error) { const message = error instanceof Error ? error.message : String(error); setCapabilityError(message); console.error('生成能力切换失败', message) }
  }
  function composer(node: GenerationNode) {
    if (node.kind === 'output') return null
    if (node.kind === 'prompt') return <div className="canvas-composer"><header>文字输入<span>连接后作为动作描述</span></header><textarea className="nodrag" aria-label="文字输入内容" maxLength={12000} value={node.text} onFocus={remember} onChange={event => changeNode({ ...node, text: event.target.value })} placeholder="描述人物、动作与镜头"/>
      <AiAssist className="nodrag nowheel" placeholder="说说想要什么画面，比如：TA 在雨里撑着伞回头笑" onWrite={async need => { const text = await draftPrompt('video', need, node.text); promptBefore.current.set(node.id, node.text); remember(); changeNode({ ...node, text }) }} onUndo={() => { const before = promptBefore.current.get(node.id); if (before === undefined) return; remember(); changeNode({ ...node, text: before }); promptBefore.current.delete(node.id) }}/></div>
    if ('assetId' in node) {
      const kind = node.kind === 'image-reference' ? 'image' : node.kind === 'video-reference' ? 'video' : 'audio'
      return <div className="canvas-composer reference-composer"><header>{labels[node.kind]}<button onClick={() => setPicker({ nodeId: node.id, kind })}><FolderInput size={14}/>{node.assetId ? '更换素材' : '选择素材'}</button></header><p>{output(node)?.name || '从素材库选择，或导入本地文件。'}</p></div>
    }
    const ready = runtime.setup ? runtime.setup.engineReady && runtime.setup.licenseAccepted && runtime.status !== 'error' && runtime.setup.profiles.some(profile => profile.variant === node.variant && profile.ready) : runtime.status === 'ready'
    const setupLabel = runtime.setup?.state === 'installing' ? '查看安装' : runtime.status === 'error' ? '检查环境' : '准备模型'
    const running = projectJobs.some(job => job.nodeId === node.id && !terminal.has(job.state))
    const job = projectJobs.find(job => job.nodeId === node.id && !terminal.has(job.state)), locked = running || submitting === node.id
    return <div className="canvas-composer"><header><div className="composer-mode"><strong>视频生成</strong><GenerationCapability node={node} runtime={runtime} disabled={locked} onChange={variant => changeCapability(node.id, variant)}/></div><button className="text-button" aria-label="高级生成设置" onClick={() => setParameters(node.id)}><SlidersHorizontal size={14}/>高级</button></header><div className="composer-inputs">{refs(node, <div className="reference-add-tools">{(node.variant === 'fl2va' ? ['first-frame', 'last-frame'] as const : ['reference'] as const).map(role => <button disabled={locked} key={role} onClick={() => setPicker({ nodeId: node.id, role, ...(role !== 'reference' ? { kind: 'image' as const } : {}) })}><Plus size={13}/>{{ reference: '添加参考', 'first-frame': '首帧', 'last-frame': '尾帧' }[role]}</button>)}</div>)}</div><textarea aria-label="视频生成描述" disabled={locked} maxLength={12000} value={node.prompt || ''} placeholder={node.variant === 'ref2va' ? '描述你想生成的画面，已连接的素材会自动作为参考…' : '描述画面、人物动作和镜头运动…'} onFocus={remember} onChange={event => changeNode({ ...node, prompt: event.target.value })}/><div className="composer-hint" aria-live="polite">{locked ? `${job?.stage || '正在提交'} · 本次输入已锁定` : inputStatus(node) || '\u00a0'}</div><div className="canvas-composer-bottom"><GenerationControls node={node} disabled={locked} onChange={(next, undoable = true) => { if (undoable) remember(); changeNode(next) }} onEditStart={remember}/>{job ? <button className="canvas-submit" disabled={job.state === 'cancelling'} onClick={() => void request({ type: 'generation.cancel', jobId: job.id }).catch(() => {})}><Square size={12}/>{job.state === 'cancelling' ? '取消中' : '取消'}</button> : <button className="canvas-submit primary" aria-label={ready ? '生成视频' : '配置本地生成'} disabled={locked || pending} onClick={() => ready ? void generate(node) : onSettings()}>{ready ? <><ArrowUp size={15}/>生成</> : <><Settings2 size={14}/>{setupLabel}</>}</button>}</div>{capabilityError && <div className="generation-option-error" role="alert"><span>{capabilityError}</span><button onClick={() => void request({ type: 'app.copy-diagnostics' }, '诊断信息已复制').catch(() => {})}><Copy size={12}/>复制诊断</button><button aria-label="关闭能力提示" onClick={() => setCapabilityError('')}><X size={12}/></button></div>}</div>
  }
  const flowNodes: FlowNode[] = project.nodes.map(node => {
    const asset = output(node), job = projectJobs.filter(job => job.nodeId === owner(node)).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))[0]
    const versions = projectJobs.filter(item => item.nodeId === owner(node) && item.state === 'succeeded' && item.outputAssetId).sort((a,b)=>a.createdAt.localeCompare(b.createdAt))
    const displayed = generationOutputJob(projectJobs, owner(node), node.resultJobId)
    const resultLabel = asset && displayed ? `版本 ${versions.findIndex(item=>item.id===displayed.id)+1}${displayed.id===versions.at(-1)?.id?' · 最新':''}` : ''
    const rawName = asset?.name || '', isStorageName = /^[a-f0-9]{8}-[a-f0-9-]{27,}\.[a-z0-9]+$/i.test(rawName)
    const title = node.name ?? (node.kind === 'h3-generate' ? `视频 ${String(project.nodes.filter(item=>item.kind==='h3-generate').findIndex(item=>item.id===node.id)+1).padStart(2,'0')}` : isStorageName ? '生成视频' : rawName.replace(/\.[^.]+$/, '') || labels[node.kind])
    return { id: node.id, type: 'media', position: node.position, measured: measurements[node.id], selected: selectedIds.includes(node.id), data: { node, asset, job, title, resultLabel, renameStart: remember, rename: value => changeNode({...node, name:value}), multiSelected: selectedIds.length > 1 && selectedIds.includes(node.id), references: project.edges.filter(edge => edge.target === node.id).length, copyDiagnostics: () => void request({ type: 'app.copy-diagnostics' }, '诊断信息已复制').catch(() => {}),
      tools: <><button title="复制节点和输入为独立变体" onClick={() => branch(node.id)}><CopyPlus size={13}/>变体</button>{asset && <button aria-label="打开素材预览" onClick={() => setPreview({ asset, nodeId: node.id })}><Maximize2 size={13}/>{versions.length ? '预览与版本' : '预览'}</button>}{asset?.kind === 'video' && <button onClick={() => onEdit(asset)}><Film size={13}/>做成演出</button>}<button aria-label="删除所选节点" onClick={() => remove([node.id])}><Trash2 size={13}/></button></>, composer: selectedIds.length === 1 && selectedIds[0] === node.id ? composer(node) : null } }

  })
  const flowEdges = useMemo<Edge[]>(() => project.edges.map(edge => ({ ...edge, type: 'media-reference', hidden: !lines, selected: selectedEdge === edge.id, className: selectedIds.includes(edge.target) ? 'canvas-edge-related' : '', interactionWidth: 20 })), [project.edges, lines, selectedEdge, selectedIds])
  const navigation = active ? document.getElementById('workspace-navigation') : null
  const statusSlot = active ? document.getElementById('workspace-status') : null
  const selectedConnection = project.edges.find(edge => edge.id === selectedEdge)
  return <section className="generation-page" hidden={!active} onKeyDown={event => {
    if (interactionBlocked) return
    if ((event.target as HTMLElement).closest('input,textarea,select')) return
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'z') { event.preventDefault(); undo(event.shiftKey) }
    if (event.key === 'Escape') { if (menu) setMenu(undefined); else { setSelectedIds([]); setSelectedEdge('') } }
  }}>
    <WorkspaceHeader active={active} title={<><input className="studio-project-name" aria-label="项目名称" value={project.name} maxLength={120} onFocus={remember} onChange={event => mutate(value => ({...value,name:event.target.value}),false)}/><button className={`canvas-save ${save.error ? 'error' : ''}`} aria-label="保存画布" title={save.error || '项目保存在本机'} onClick={() => void save.flush().catch(() => {})}><Check size={12}/><span>{save.status}</span></button></>} actions={null}/>
    {navigation && createPortal(<><div className="studio-nav-heading">项目<button className="icon-button" aria-label="新建 AI 创作项目" onClick={() => void choose(createGenerationProject())}><Plus size={13}/></button></div><div className="generation-project-list">{records.map(record => <button key={record.project.id} className={record.project.id === project.id ? 'active' : ''} onClick={() => void choose(record.project)}><Workflow size={14}/><span>{record.project.name || '未命名作品'}</span></button>)}{!records.some(record => record.project.id === project.id) && <button className="active"><Workflow size={14}/><span>{project.name}</span></button>}</div></>, navigation)}
    <div className="generation-stage" ref={stage}>
      <ReactFlow key={project.id} proOptions={{ hideAttribution: true }} nodes={flowNodes} edges={flowEdges} nodeTypes={nodeTypes} edgeTypes={edgeTypes} onNodesChange={changeNodes} onEdgesChange={changeEdges} onConnect={connect} isValidConnection={connection => !connectionError(project, connection.source, connection.target)}
        onNodeDragStart={remember} onNodeClick={() => { setSelectedEdge(''); setMenu(undefined) }} onNodeContextMenu={(event, node) => { event.preventDefault(); setSelectedIds(current => current.includes(node.id) ? current : [node.id]); setSelectedEdge(''); setMenu(undefined) }}
        onEdgeClick={(_, edge) => { setSelectedEdge(edge.id); setSelectedIds([]); setMenu(undefined) }}
        onPaneClick={event => { setSelectedIds([]); setSelectedEdge(''); setMenu(undefined); if (event.detail === 2) openMenu({ x: event.clientX, y: event.clientY }) }}
        onPaneContextMenu={event => { event.preventDefault(); openMenu({ x: event.clientX, y: event.clientY }) }}
        onConnectEnd={(event, connection) => { if (!connection.isValid && !connection.toNode && connection.fromNode && connection.fromHandle?.type === 'source') { const pointer = 'changedTouches' in event ? event.changedTouches[0] : event; openMenu({ x: pointer.clientX, y: pointer.clientY }, connection.fromNode.id) } }}
        defaultViewport={project.viewport} onMoveEnd={(_, viewport) => { const saved = latest.current.viewport; if (saved.x !== viewport.x || saved.y !== viewport.y || saved.zoom !== viewport.zoom) mutate(value => ({ ...value, viewport }), false) }}
        onlyRenderVisibleElements minZoom={0.35} maxZoom={2} panOnDrag={hand ? true : [1, 2]} selectionOnDrag={!hand} selectionMode={SelectionMode.Partial} panOnScroll zoomOnScroll={false} zoomOnDoubleClick={false} panActivationKeyCode="Space" multiSelectionKeyCode="Shift" deleteKeyCode={active && !interactionBlocked ? ['Backspace', 'Delete'] : null} disableKeyboardA11y={!active || interactionBlocked}>
        <Background gap={22} size={1}/>
        {active && !interactionBlocked && selectedIds.length > 1 && selectedIds.every(id => measurements[id]) && <CanvasBatchConnections key={`${project.id}:${[...selectedIds].sort().join(',')}`} nodes={flowNodes.filter(node => node.selected)} targets={project.nodes.filter(node => node.kind === 'h3-generate' && !selectedIds.includes(node.id)).map((node,index)=>({id:node.id,label:node.name || `视频生成 ${index+1}`}))} check={batchCheck} onConnect={batchConnect} onCreate={batchCreate} copyDiagnostics={()=>void request({type:'app.copy-diagnostics'},'诊断信息已复制').catch(()=>{})}/>}

        <Panel position="bottom-left" className="canvas-toolbar"><button aria-label="添加节点" className="canvas-add" onClick={event => { const box = event.currentTarget.getBoundingClientRect(); openMenu({ x: box.x, y: box.y - 230 }) }}><Plus size={17}/></button><i/><button aria-label="选择与框选" aria-pressed={!hand} onClick={() => setHand(false)}><MousePointer2 size={15}/></button><button aria-label="平移画布" aria-pressed={hand} onClick={() => setHand(true)}><Hand size={15}/></button><i/><button aria-label="撤销画布操作" disabled={!history.length} onClick={() => undo()}><Undo2 size={14}/></button><button aria-label="重做画布操作" disabled={!future.length} onClick={() => undo(true)}><Redo2 size={14}/></button><button aria-label="显示连线" aria-pressed={lines} onClick={() => setLines(!lines)}><Workflow size={14}/></button><i/><button aria-label="画布操作帮助" title="画布操作帮助" onClick={() => setHelp(true)}><CircleHelp size={15}/></button></Panel>
        <Panel position="bottom-right"><ViewTools onFit={() => { setSelectedIds([]); void flow.fitView({ padding: .2, maxZoom: 1, duration: 0 }) }}/></Panel>
      </ReactFlow>
      {menu && <div className="canvas-add-menu" role="group" aria-label="添加节点菜单" style={{ left: menu.x, top: menu.y }}><header>{menu.source ? '连接到新节点' : '添加到画布'}<button className="icon-button" aria-label="关闭添加菜单" onClick={() => setMenu(undefined)}><X size={12}/></button></header>{(menu.source ? (['h3-generate'] as const).filter(kind => { const draft = newGenerationNode(kind, menu.position); return !connectionError({ ...project, nodes: [...project.nodes, draft] }, menu.source!, draft.id) }) : ['h3-generate', 'prompt', 'image-reference', 'video-reference', 'audio-reference'] as const).map(kind => { const Icon = icons[kind]; return <button key={kind} onClick={() => add(kind, menu.position, menu.source)}><Icon size={15}/>{labels[kind]}</button> })}</div>}
      {selectedConnection && <div className="canvas-connection-tools"><Link2 size={13}/><span>素材引用</span><button onClick={() => disconnect(selectedConnection.id)}><Unlink size={13}/>断开</button></div>}

      {statusSlot && createPortal(<div className="canvas-status" role="status"><span>{save.error || message}</span>{(save.error || message && !successfulNotice) && <button aria-label="复制画布诊断" onClick={() => void request({type:'app.copy-diagnostics'},'诊断信息已复制').catch(()=>{})}><Copy size={12}/>复制诊断</button>}{message && <button aria-label="关闭画布提示" onClick={()=>setMessage('')}><X size={12}/></button>}</div>,statusSlot)}
    </div>
    {active && help && <Modal title="画布操作" onClose={()=>setHelp(false)} className="canvas-help"><dl><div><dt>添加素材或生成节点</dt><dd>点击左下角 +，或双击 / 右键点击空白处。</dd></div><div><dt>连接参考</dt><dd>拖动节点右侧 + 到生成节点。按住 Shift 多选后，可从共同选框一次连接多个素材。</dd></div><div><dt>移动与缩放</dt><dd>按住空格拖动画布；滚轮平移，右下角调整缩放或显示全部节点。</dd></div><div><dt>编辑与结果</dt><dd>选中节点后直接编辑名称、参考和描述；预览与版本中可查看历史结果。查看旧版不会修改下游引用。</dd></div><div><dt>撤销</dt><dd>Ctrl + Z 撤销，Ctrl + Shift + Z 重做。</dd></div></dl></Modal>}
    {active && picker && <AssetPicker title={picker.role === 'first-frame' ? '选择首帧图片' : picker.role === 'last-frame' ? '选择尾帧图片' : picker.role ? '选择参考素材' : '选择素材'} confirm="添加参考" choices={project.nodes.filter(canPickNode).flatMap(node => { const asset = output(node, true); return asset ? [{ key: node.id, nodeId: node.id, asset, label: node.name || labels[node.kind] }] : [] })} assets={assets} kinds={picker.kind ? [picker.kind] : ['image', 'video', 'audio']} importPurpose="generation" onPick={([choice]) => pickAsset(choice)} onClose={() => setPicker(undefined)}/>}
    {active && parameters && (() => { const node = project.nodes.find(item => item.id === parameters); return node?.kind === 'h3-generate' ? <GenerationParameters node={node} disabled={nodeBusy(node.id)} onChange={next => { remember(); changeNode(next) }} onClose={() => setParameters('')}/> : null })()}
    {active && preview && <MediaViewer asset={preview.asset} assets={assets} request={request} onClose={() => setPreview(undefined)} onEdit={onEdit} onWallpaper={onWallpaper && (async a => { await onWallpaper(a); setPreview(undefined) })} onTuling={onTuling && (async a => { await onTuling(a); setPreview(undefined) })} onTeach={onTeach && (a => { setPreview(undefined); onTeach(a) })} versions={projectJobs.filter(job => job.nodeId === owner(project.nodes.find(node => node.id === preview.nodeId)!) && job.state === 'succeeded').sort((a, b) => b.createdAt.localeCompare(a.createdAt))} onUse={job => { const node = project.nodes.find(item => item.id === preview.nodeId); if (node) { remember(); changeNode({ ...node, resultJobId: job.id }) }; setMessage('节点显示已选版本 · 下游提交仍取最新成功结果') }} onRestore={job => { if (!job.input || nodeBusy(job.nodeId)) throw new Error('请先完成或取消当前任务'); const next = restoreGenerationInput(project, job.nodeId, job.input); mutate(() => next); setSelectedIds([job.nodeId]); setMessage('已恢复描述、参数与独立参考，可撤销') }} onDerived={asset => { const source = project.nodes.find(node => node.id === preview.nodeId); if (!source || project.nodes.length >= 64) return; const node = { ...newGenerationNode(`${asset.kind}-reference`, { x: source.position.x + 300, y: source.position.y + 220 }), assetId: asset.id } as GenerationNode; mutate(value => ({ ...value, nodes: [...value.nodes, node] })) }}/ >}
    {active && deleteIds && <Modal dismissible={!deleting} title="删除生成中的节点" onClose={() => { if (!deleting) setDeleteIds(undefined) }} className="parameter-modal"><div className="parameter-body"><p>删除前需要停止这些节点的生成任务。已完成的素材和其他节点将保留。</p>{deleting && <p role="status">正在等待引擎清理，完成后删除节点…</p>}</div><footer className="modal-actions"><button disabled={deleting} onClick={() => setDeleteIds(undefined)}>返回</button><button className="primary" disabled={deleting} onClick={() => { setDeleting(true); void Promise.all(projectJobs.filter(job => deleteIds.includes(job.nodeId) && !terminal.has(job.state)).map(job => request({ type: 'generation.cancel', jobId: job.id }))).catch(() => setDeleting(false)) }}>取消任务并删除</button></footer></Modal>}
  </section>
}
export function GenerationCanvas(props: Props) { return <ReactFlowProvider><GenerationCanvasInner {...props}/></ReactFlowProvider> }
