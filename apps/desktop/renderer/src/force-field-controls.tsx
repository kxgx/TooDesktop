import { useRef, useState, useLayoutEffect, type PointerEvent } from 'react'
import type { DesktopLayout, ForceFieldAction } from '../../../../packages/contracts/index.ts'
import { compileField, fieldVector, forceFieldNames } from '../../../../packages/events/force-fields.ts'
import { Select } from './ui/select.tsx'

function Value({label,value,min,max,step=1,unit='',change}:{label:string;value:number;min:number;max:number;step?:number;unit?:string;change(n:number):void}) {
  const [text,setText]=useState(String(value))
  useLayoutEffect(()=>setText(String(value)),[value])
  return <label className="editor-field"><span>{label}</span><div className="number-control"><input aria-label={label} type="number" min={min} max={max} step={step} value={text} onChange={e=>setText(e.target.value)} onKeyDown={e=>{if(e.key==='Enter')e.currentTarget.blur()}} onBlur={()=>{const n=text.trim()?Number(text):NaN;if(!Number.isFinite(n)){setText(String(value));return}const next=Math.max(min,Math.min(max,n));setText(String(next));if(next!==value)change(next)}}/><span>{unit}</span></div></label>
}
export function ForceFieldInspector({action,change}:{action:ForceFieldAction;change(patch:Partial<ForceFieldAction>):void}) {
  const a=action
  return <div className="inspector-group force-field-inspector">
    <label className="editor-field">作用方式<Select aria-label="力场类型" value={a.forceType} onChange={e=>change({forceType:e.target.value as ForceFieldAction['forceType']})}>{Object.entries(forceFieldNames).map(([key,name])=><option key={key} value={key}>{name}</option>)}</Select></label>
    <div className="field-pair"><Value label="持续施力" value={a.durationMs/1000} min={.2} max={Number.MAX_SAFE_INTEGER/1000} step={.1} unit="秒" change={n=>change({durationMs:Math.round(n*1000)})}/><Value label="力场强度" value={a.strength} min={0} max={8} step={.1} unit="×" change={strength=>change({strength})}/></div>
    {a.forceType==='directional'?<><div className="effect-strength" role="group" aria-label="推力方向">{[{name:'向左',angle:180},{name:'向右',angle:0},{name:'向上',angle:-90},{name:'向下',angle:90}].map(t=><button key={t.name} aria-pressed={a.angleDeg===t.angle} className={a.angleDeg===t.angle?'selected':''} onClick={()=>change({angleDeg:t.angle})}>{t.name}</button>)}</div><Value label="推力角度" value={a.angleDeg} min={-180} max={180} unit="°" change={angleDeg=>change({angleDeg})}/></>:<div className="field-pair">{(['x','y'] as const).map(key=><Value key={key} label={key==='x'?'中心横向位置':'中心纵向位置'} value={Math.round(a.center[key]*1000)/10} min={0} max={100} step={.1} unit="%" change={n=>change({center:{...a.center,[key]:n/100}})}/>)}</div>}
    <label className="editor-field">作用范围<Select aria-label="力场形状" value={a.shape} onChange={e=>change({shape:e.target.value as ForceFieldAction['shape']})}><option value="rectangle">矩形</option><option value="ellipse">椭圆</option></Select></label>
    <Value label="边缘柔化" value={Math.round(a.feather*100)} min={0} max={100} unit="%" change={n=>change({feather:n/100})}/>
    {a.forceType==='attract'&&<Value label="中心减速" value={a.damping} min={0} max={12} step={.5} change={damping=>change({damping})}/>}
    <p className="physics-note">在画面中拖动范围框和方向手柄。图标中心进入范围才受力；多个力场叠加，片段结束后仍保持惯性。</p>
    {a.forceType==='attract'&&<p className="library-footnote">中心减速帮助聚合，图标仍受重力并互相碰撞，不会重叠到同一点。</p>}
    <details className="advanced-settings"><summary>精确范围 · {a.coordinateSpace === 'primary' ? '主屏幕' : '整个桌面'}</summary><div className="field-pair">{(['x','y','width','height'] as const).map((key,i)=><Value key={key} label={['力场左边','力场上边','力场宽度','力场高度'][i]} value={Math.round(a.region[key]*1000)/10} min={key==='width'||key==='height'?.1:0} max={100} step={.1} unit="%" change={n=>{const r={...a.region,[key]:n/100};r.x=Math.min(.999,r.x);r.y=Math.min(.999,r.y);r.width=Math.max(.001,Math.min(r.width,1-r.x));r.height=Math.max(.001,Math.min(r.height,1-r.y));change({region:r})}}/>)}</div></details>
  </div>
}

export function ForceFieldGuide({action:source,desktop,view,editing,onStart,onChange}:{action:ForceFieldAction;desktop:DesktopLayout;view:DesktopLayout['bounds'];editing:boolean;onStart():void;onChange(patch:Partial<ForceFieldAction>):void}) {
  const [draft,setDraft]=useState<ForceFieldAction>()
  const action=draft||source
  const f=compileField(action,desktop), b=desktop.bounds,ox=b.x-view.x,oy=b.y-view.y
  const scale=useRef(1), gesture=useRef<{kind:'center'|'angle';original:ForceFieldAction;recorded:boolean;patch?:Partial<ForceFieldAction>}|undefined>(undefined)
  const root=useRef<SVGSVGElement>(null),v={x:0,y:0,damping:0}
  const [pixel,setPixel]=useState(view.width/600)
  useLayoutEffect(()=>{const svg=root.current;if(!svg)return;const update=()=>setPixel(view.width/Math.max(1,svg.getBoundingClientRect().width));const observer=new ResizeObserver(update);observer.observe(svg);update();return()=>observer.disconnect()},[view.width])
  const sx=f.left+ox,sy=f.top+oy,cx=f.cx+ox,cy=f.cy+oy
  const radius=Math.max(32*pixel,Math.min(f.width,f.height)*.3),ax=cx+f.dx*radius,ay=cy+f.dy*radius
  const arrows=[]
  for(let row=0;row<5;row++)for(let col=0;col<7;col++){
    const x=f.left+(col+.5)*f.width/7,y=f.top+(row+.5)*f.height/5
    fieldVector(f,x,y,v);const n=Math.hypot(v.x,v.y);if(n<.001)continue
    const length=Math.min(f.width/7,f.height/5)*.5*Math.min(1,n/3),dx=v.x/n*length,dy=v.y/n*length,ex=x+ox+dx/2,ey=y+oy+dy/2
    arrows.push(<path key={`${row}-${col}`} d={`M${x+ox-dx/2},${y+oy-dy/2} L${ex},${ey} m${-dx*.3+dy*.2},${-dy*.3-dx*.2} L${ex},${ey} l${-dx*.3-dy*.2},${-dy*.3+dx*.2}`}/> )
  }
  function start(e:PointerEvent<SVGCircleElement>,kind:'center'|'angle') {if(e.button!==0)return;e.preventDefault();e.stopPropagation();e.currentTarget.focus();e.currentTarget.setPointerCapture(e.pointerId);gesture.current={kind,original:structuredClone(action),recorded:false};scale.current=view.width/root.current!.getBoundingClientRect().width}
  function cancel(){gesture.current=undefined;setDraft(undefined)}
  function move(e:PointerEvent<SVGCircleElement>) {
    const g=gesture.current;if(!g||!e.currentTarget.hasPointerCapture(e.pointerId))return
    const rect=root.current!.getBoundingClientRect(),x=(e.clientX-rect.left)*scale.current-ox,y=(e.clientY-rect.top)*scale.current-oy
    g.patch=g.kind==='center'?{center:{x:Math.max(0,Math.min(1,(x-f.left)/f.width)),y:Math.max(0,Math.min(1,(y-f.top)/f.height))}}:{angleDeg:Math.round(Math.atan2(y-f.cy,x-f.cx)*180/Math.PI)}
    setDraft({...g.original,...g.patch})
  }
  const controls={onPointerMove:move,onPointerUp:(e:PointerEvent<SVGCircleElement>)=>{const patch=gesture.current?.patch;if(patch){onStart();onChange(patch)}gesture.current=undefined;setDraft(undefined);e.currentTarget.releasePointerCapture(e.pointerId)},onPointerCancel:cancel,onLostPointerCapture:cancel}
  return <svg ref={root} className="force-field-guide" viewBox={`0 0 ${view.width} ${view.height}`} aria-label={`${forceFieldNames[action.forceType]}辅助线`}>
    <g className="force-field-vectors">{action.shape==='ellipse'?<ellipse cx={sx+f.width/2} cy={sy+f.height/2} rx={f.width/2} ry={f.height/2}/>:<rect x={sx} y={sy} width={f.width} height={f.height}/>}<g className="force-field-feather">{action.shape==='ellipse'?<ellipse cx={sx+f.width/2} cy={sy+f.height/2} rx={f.width/2*(1-action.feather)} ry={f.height/2*(1-action.feather)}/>:<rect x={sx+f.width*action.feather/2} y={sy+f.height*action.feather/2} width={f.width*(1-action.feather)} height={f.height*(1-action.feather)}/>}</g><g>{arrows}</g></g>
    {editing&&<g className="force-field-gizmo"><line x1={cx} y1={cy} x2={ax} y2={ay} visibility={action.forceType==='directional'?'visible':'hidden'}/><circle role="slider" tabIndex={0} aria-label="力场中心手柄" aria-valuetext={`${Math.round(action.center.x*100)}%, ${Math.round(action.center.y*100)}%`} cx={cx} cy={cy} r={9*pixel} onPointerDown={e=>start(e,'center')} {...controls} onKeyDown={e=>{if(e.key==='Escape'){e.stopPropagation();cancel()}else if(e.key.startsWith('Arrow')){e.preventDefault();e.stopPropagation();onStart();onChange({center:{x:Math.max(0,Math.min(1,action.center.x+(e.key==='ArrowLeft'?-.01:e.key==='ArrowRight'?.01:0))),y:Math.max(0,Math.min(1,action.center.y+(e.key==='ArrowUp'?-.01:e.key==='ArrowDown'?.01:0)))}})}}}/>{action.forceType==='directional'&&<circle role="slider" tabIndex={0} aria-label="力场方向手柄" aria-valuemin={-180} aria-valuemax={180} aria-valuenow={action.angleDeg} cx={ax} cy={ay} r={9*pixel} onPointerDown={e=>start(e,'angle')} {...controls} onKeyDown={e=>{if(e.key==='Escape'){e.stopPropagation();cancel()}else if(e.key.startsWith('Arrow')){e.preventDefault();e.stopPropagation();onStart();onChange({angleDeg:Math.max(-180,Math.min(180,action.angleDeg+(['ArrowLeft','ArrowUp'].includes(e.key)?-5:5)))})}}}/>}</g>}
  </svg>
}
