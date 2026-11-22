import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from 'react'
import { getBezierPath, getNodesBounds, Position, useReactFlow, useViewport, type Node } from '@xyflow/react'
import { Copy, Link2, Plus, X } from 'lucide-react'

type Point = { x:number; y:number }
type Props = {
  nodes: Node[]
  targets: {id:string; label:string}[]
  check(targetId:string): string | undefined
  onConnect(targetId:string): void
  onCreate(position:Point): void
  copyDiagnostics(): void
}

/** Screen-space controls keep a usable hit area at every canvas zoom. */
export function CanvasBatchConnections({nodes,targets,check,onConnect,onCreate,copyDiagnostics}:Props) {
  const root = useRef<HTMLDivElement>(null), gesture = useRef<{start:Point; points:Point[]; moved:boolean} | undefined>(undefined)
  const {x,y,zoom} = useViewport(), flow = useReactFlow()
  const [drag,setDrag] = useState<{point:Point; anchor?:Point; target?:string; error?:string; box?:{x:number;y:number;width:number;height:number}}>()
  const [menu,setMenu] = useState<{point:Point; position:Point; newOnly:boolean}>(), [error,setError] = useState('')
  const [size,setSize] = useState({width:1000,height:800})
  const bounds = getNodesBounds(nodes)
  const selection = {left: x+bounds.x*zoom-14, top:y+bounds.y*zoom-10, width:bounds.width*zoom+28, height:bounds.height*zoom+20}
  const surface = () => root.current!.parentElement!
  const stop = () => { gesture.current=undefined; setDrag(undefined) }
  useLayoutEffect(() => {
    const element=surface(), measure=()=>setSize({width:element.clientWidth,height:element.clientHeight})
    measure(); const observer=new ResizeObserver(measure); observer.observe(element)
    return ()=>observer.disconnect()
  },[])
  useEffect(() => {
    const cancel = (event:KeyboardEvent) => { if (event.key==='Escape' && (gesture.current || menu)) { event.preventDefault(); event.stopPropagation(); stop(); setMenu(undefined) } }
    window.addEventListener('keydown',cancel,true); window.addEventListener('blur',stop)
    return () => { window.removeEventListener('keydown',cancel,true); window.removeEventListener('blur',stop) }
  },[menu])
  function showMenu(client:Point, newOnly=false) {
    const rect=surface().getBoundingClientRect()
    setMenu({point:{x:Math.max(12,Math.min(rect.width-272,client.x-rect.x)),y:Math.max(56,Math.min(rect.height-280,client.y-rect.y))},position:newOnly?flow.screenToFlowPosition(client):{x:bounds.x+bounds.width+140,y:bounds.y},newOnly})
  }
  function hit(client:Point) {
    const rect=surface().getBoundingClientRect(), point={x:client.x-rect.x,y:client.y-rect.y}
    if (point.x<0 || point.y<0 || point.x>rect.width || point.y>rect.height) return {point,error:'已离开画布，松开取消连接'}
    // Ignore the multi-selection drag rectangle so enclosed unselected targets remain reachable.
    const elements=document.elementsFromPoint(client.x,client.y)
    const covered=elements.some(el=>el.closest('.react-flow__panel,.canvas-inspector,.canvas-add-menu,.canvas-composer-toolbar'))
    if (covered) return {point,error:'请拖到生成节点或画布空白处'}
    const element=elements.map(el=>el.closest<HTMLElement>('.react-flow__node')).find(Boolean)
    const target=element?.dataset.id
    const box=element?.getBoundingClientRect()
    const port=element?.querySelector('.react-flow__handle.target')?.getBoundingClientRect()
    return {point,target,error:target?check(target):undefined,anchor:port?{x:port.x+port.width/2-rect.x,y:port.y+port.height/2-rect.y}:undefined,box:box?{x:box.x-rect.x,y:box.y-rect.y,width:box.width,height:box.height}:undefined}
  }
  function down(event:PointerEvent<HTMLButtonElement>) {
    if (event.button!==0) return
    event.preventDefault(); event.stopPropagation(); event.currentTarget.focus(); event.currentTarget.setPointerCapture(event.pointerId)
    const rect=surface().getBoundingClientRect()
    const points=nodes.map(node=>{
      const element=surface().querySelector<HTMLElement>(`.react-flow__node[data-id="${node.id}"] .react-flow__handle.source`), port=element?.getBoundingClientRect()
      return port ? {x:port.x+port.width/2-rect.x,y:port.y+port.height/2-rect.y} : {x:x+(node.position.x+(node.measured?.width||190))*zoom,y:y+(node.position.y+(node.measured?.height||160)/2)*zoom}
    })
    gesture.current={start:{x:event.clientX,y:event.clientY},points,moved:false}; setError(''); setMenu(undefined)
  }
  function move(event:PointerEvent<HTMLButtonElement>) {
    const current=gesture.current; if (!current) return
    if (Math.hypot(event.clientX-current.start.x,event.clientY-current.start.y)>4) current.moved=true
    if (current.moved) setDrag(hit({x:event.clientX,y:event.clientY}))
  }
  function perform(action:()=>void) {
    try { action(); setMenu(undefined); setError('') }
    catch (cause) { const message=cause instanceof Error?cause.message:String(cause); setError(message); console.error('画布批量连线失败',{error:message,sourceCount:nodes.length}) }
  }
  function up(event:PointerEvent<HTMLButtonElement>) {
    const current=gesture.current; if (!current) return
    event.stopPropagation()
    const client={x:event.clientX,y:event.clientY}, result=hit(client)
    stop(); event.currentTarget.releasePointerCapture(event.pointerId)
    if (!current.moved) { showMenu(client); return }
    if (result.error) { perform(()=>{throw new Error(result.error)}); return }
    if (result.target) perform(()=>onConnect(result.target!))
    else showMenu(client,true)
  }
  return <div className="canvas-batch-layer" ref={root}>
    <div className="canvas-batch-outline" style={selection}/>
    <div className="canvas-batch-toolbar nodrag nopan" style={{left:Math.max(12,Math.min(size.width-238,selection.left)),top:Math.max(56,Math.min(size.height-112,selection.top-38))}} onClick={event=>event.stopPropagation()}>
      <span>已选 {nodes.length} 个节点</span><button aria-label="选择批量连接目标" onClick={event=>{const box=event.currentTarget.getBoundingClientRect();showMenu({x:box.left,y:box.bottom+6})}}><Link2 size={13}/>批量连线</button>
    </div>
    <button className="canvas-batch-port nodrag nopan" aria-label={`批量连接 ${nodes.length} 个节点`} title="拖到生成节点批量连接；拖到空白处新建" style={{left:Math.max(12,Math.min(size.width-44,selection.left+selection.width-2)),top:Math.max(56,Math.min(size.height-90,selection.top+selection.height/2-16))}} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={stop} onLostPointerCapture={stop} onClick={event=>{event.stopPropagation();if(event.detail===0){const box=event.currentTarget.getBoundingClientRect();showMenu({x:box.left,y:box.bottom})}}}><Plus size={15}/></button>
    {drag && <>
      <svg className={`canvas-batch-wires ${drag.error?'invalid':''}`} aria-hidden="true">{gesture.current?.points.map((point,index)=><path key={nodes[index].id} d={getBezierPath({sourceX:point.x,sourceY:point.y,targetX:(drag.anchor||drag.point).x,targetY:(drag.anchor||drag.point).y,sourcePosition:Position.Right,targetPosition:Position.Left})[0]}/>)}</svg>
      {drag.box && <div className={`canvas-batch-target ${drag.error?'invalid':''}`} style={{left:drag.box.x-4,top:drag.box.y-4,width:drag.box.width+8,height:drag.box.height+8}}/>}
      <div className="canvas-batch-hint" role="status" style={{left:Math.max(12,Math.min(surface().clientWidth-300,drag.point.x+18)),top:Math.max(56,Math.min(surface().clientHeight-90,drag.point.y+18))}}>{drag.error || (drag.target?`松开连接 ${nodes.length} 个节点`:'松开后新建视频生成')}</div>
    </>}
    {menu && <div className="canvas-batch-menu nodrag nopan nowheel" role="group" aria-label="批量连接目标" style={{left:menu.point.x,top:menu.point.y}} onClick={event=>event.stopPropagation()}>
      <header><span>{nodes.length} 个节点 · 批量连接</span><button aria-label="关闭批量连接菜单" onClick={()=>setMenu(undefined)}><X size={13}/></button></header>
      <button onClick={()=>perform(()=>onCreate(menu.position))}><Plus size={14}/>新建视频生成</button>
      {!menu.newOnly && <div className="canvas-batch-targets">{targets.length ? targets.map(target=>{const reason=check(target.id);return <button key={target.id} disabled={Boolean(reason)} title={reason} onClick={()=>perform(()=>onConnect(target.id))}><span>{target.label}</span>{reason && <small>{reason}</small>}</button>}) : <p>没有可接入的现有生成节点</p>}</div>}
    </div>}
    {error && <div className="canvas-batch-error nodrag nopan" role="alert"><span>{error}</span><button onClick={copyDiagnostics}><Copy size={12}/>复制诊断</button><button aria-label="关闭批量连接提示" onClick={()=>setError('')}><X size={13}/></button></div>}
  </div>
}
