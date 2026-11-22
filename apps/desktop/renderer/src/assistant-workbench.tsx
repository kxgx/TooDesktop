import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Files, Globe, X, Plus } from 'lucide-react'
import './assistant-workbench.css'

export type DockKind = 'files' | 'browser'
const entries = {files:{name:'文件',icon:Files},browser:{name:'浏览器',icon:Globe}}
const widthKey='too-desktop.assistant-panel-width.v1'
export function AssistantWorkbench({active,tabs,select,close,children}:{active?:DockKind;tabs:DockKind[];select(kind:DockKind):void;close():void;children:ReactNode}){
  tabs=tabs.filter(kind=>kind in entries)
  const [menu,setMenu]=useState(false),root=useRef<HTMLDivElement>(null)
  const panel=useRef<HTMLElement>(null),handle=useRef<HTMLDivElement>(null),preferred=useRef<number|undefined>(undefined),drag=useRef<{pointer:number;x:number;width:number}|undefined>(undefined),frame=useRef(0)
  const [size,setSize]=useState({width:380,max:1000}),[resizing,setResizing]=useState(false)
  function apply(width?:number){const stage=panel.current?.parentElement;if(!stage)return;const available=stage.getBoundingClientRect().width;if(!available)return;const max=Math.max(380,available-440),value=Math.round(Math.min(max,Math.max(380,width??Math.min(640,available*.42))));stage.style.setProperty('--assistant-dock-width',value+'px');setSize(old=>old.width===value&&old.max===max?old:{width:value,max})}
  function remember(){try{if(preferred.current===undefined)localStorage.removeItem(widthKey);else localStorage.setItem(widthKey,String(preferred.current))}catch{/* Layout remains usable when storage is unavailable. */}}
  function finish(){cancelAnimationFrame(frame.current);frame.current=0;const current=drag.current;drag.current=undefined;if(current&&handle.current?.hasPointerCapture(current.pointer))handle.current.releasePointerCapture(current.pointer);setResizing(false);remember()}
  useLayoutEffect(()=>{try{const value=Number(localStorage.getItem(widthKey));if(Number.isFinite(value)&&value>=380)preferred.current=value}catch{}const stage=panel.current?.parentElement;if(!stage)return;const observer=new ResizeObserver(()=>apply(preferred.current));observer.observe(stage);apply(preferred.current);window.addEventListener('blur',finish);return()=>{observer.disconnect();window.removeEventListener('blur',finish);cancelAnimationFrame(frame.current);stage.style.removeProperty('--assistant-dock-width')}},[])
  useLayoutEffect(()=>{apply(preferred.current);if(!active)finish()},[active])
  useEffect(()=>{if(!menu)return;const outside=(e:PointerEvent)=>{if(!root.current?.contains(e.target as Node))setMenu(false)};window.addEventListener('pointerdown',outside);root.current?.querySelector<HTMLButtonElement>('[role=menuitem]')?.focus();return()=>window.removeEventListener('pointerdown',outside)},[menu])
  return <aside ref={panel} className={`assistant-workbench ${resizing?'is-resizing':''}`} aria-label="工作面板" hidden={!active}>
    <div ref={handle} className="assistant-dock-resizer" role="separator" aria-label="调整聊天与工作面板宽度" aria-orientation="vertical" aria-valuemin={380} aria-valuemax={Math.round(size.max)} aria-valuenow={size.width} aria-valuetext={`工作面板宽度 ${size.width} 像素`} tabIndex={0} title="拖动调整宽度 · 双击恢复默认 · 方向键微调"
      onPointerDown={event=>{if(event.button!==0)return;event.preventDefault();event.currentTarget.focus();event.currentTarget.setPointerCapture(event.pointerId);drag.current={pointer:event.pointerId,x:event.clientX,width:size.width};setResizing(true)}}
      onPointerMove={event=>{const start=drag.current;if(!start||start.pointer!==event.pointerId)return;preferred.current=Math.min(size.max,Math.max(380,start.width+start.x-event.clientX));if(!frame.current)frame.current=requestAnimationFrame(()=>{frame.current=0;apply(preferred.current)})}}
      onPointerUp={()=>{apply(preferred.current);finish()}} onPointerCancel={finish} onLostPointerCapture={finish}
      onDoubleClick={()=>{preferred.current=undefined;apply();remember()}}
      onKeyDown={event=>{if(!['ArrowLeft','ArrowRight','Home','End','Escape'].includes(event.key))return;event.preventDefault();if(event.key==='Escape'){finish();return}preferred.current=event.key==='Home'?380:event.key==='End'?size.max:Math.min(size.max,Math.max(380,size.width+(event.key==='ArrowLeft'?1:-1)*(event.shiftKey?80:20)));apply(preferred.current);remember()}}/>
    <header><div className="assistant-workbench-tabs" role="tablist" aria-label="工作面板标签">{tabs.map(kind=>{const Icon=entries[kind].icon;return <button key={kind} role="tab" aria-selected={active===kind} onClick={()=>select(kind)}><Icon size={14}/><span>{entries[kind].name}</span></button>})}</div><div className="assistant-workbench-add" ref={root}><button className="icon-button" aria-label="添加面板" aria-expanded={menu} onClick={()=>setMenu(!menu)}><Plus size={15}/></button>{menu&&<div role="menu" aria-label="添加面板" onKeyDown={e=>{if(e.key==='Escape'){setMenu(false);root.current?.querySelector<HTMLButtonElement>('button')?.focus()}if(['ArrowDown','ArrowUp'].includes(e.key)){e.preventDefault();const buttons=[...e.currentTarget.querySelectorAll<HTMLButtonElement>('button')],i=buttons.indexOf(document.activeElement as HTMLButtonElement);buttons[(i+(e.key==='ArrowDown'?1:-1)+buttons.length)%buttons.length]?.focus()}}}>{(Object.keys(entries) as DockKind[]).map(kind=>{const Icon=entries[kind].icon;return <button role="menuitem" key={kind} onClick={()=>{select(kind);setMenu(false)}}><Icon size={15}/>{entries[kind].name}</button>})}</div>}</div><button className="icon-button" aria-label="收起工作面板" onClick={close}><X size={15}/></button></header>
    {children}
  </aside>
}
