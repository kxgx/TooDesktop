import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowRight, ArrowUpRight, Globe, RotateCw, X } from 'lucide-react'
import type { BrowserStatus } from '../../../../packages/contracts/browser.ts'
import type { Command } from '../../../../packages/contracts/index.ts'
import './assistant-browser-panel.css'

export function AssistantBrowserPanel({tab,visible,request,navigate,close,report}:{tab?:BrowserStatus;visible:boolean;request(command:Command):Promise<unknown>;navigate(url:string):Promise<void>;close():void;report(message:string):void}) {
  const [address,setAddress]=useState(''),[busy,setBusy]=useState(false),slot=useRef<HTMLDivElement>(null)
  const callbacks=useRef({request,report});callbacks.current={request,report}
  useEffect(()=>{setAddress(tab?.url || '')},[tab?.url])
  useEffect(()=>{
    let previous='',frame=0,disposed=false
    const measure=()=>{
      frame=0;if(disposed)return
      const element=slot.current,rect=element?.getBoundingClientRect()
      const overlay=[...document.querySelectorAll('dialog[open],[role=menu],[role=listbox],.health-panel,.task-drawer')].some(e=>e.getClientRects().length)
      const bounds=visible&&tab&&rect&&rect.width>0&&rect.height>0&&!overlay?{x:Math.round(rect.x),y:Math.round(rect.y),width:Math.floor(rect.width),height:Math.floor(rect.height)}:undefined
      const key=JSON.stringify([tab?.sessionId,bounds]);if(previous===key)return;previous=key
      void callbacks.current.request({type:'assistant.browser.layout',...(bounds?{sessionId:tab!.sessionId,bounds}:{})}).catch(cause=>callbacks.current.report(String(cause)))
    }
    const schedule=()=>{if(!frame)frame=requestAnimationFrame(measure)}
    const resize=new ResizeObserver(schedule);if(slot.current)resize.observe(slot.current)
    const mutations=new MutationObserver(schedule);mutations.observe(document.body,{childList:true,subtree:true,attributes:true,attributeFilter:['open','class','style','hidden']})
    window.addEventListener('resize',schedule);schedule()
    return()=>{disposed=true;cancelAnimationFrame(frame);resize.disconnect();mutations.disconnect();window.removeEventListener('resize',schedule);void callbacks.current.request({type:'assistant.browser.layout'}).catch(()=>{})}
  },[visible,tab?.sessionId])
  async function go(){if(!address.trim()||busy)return;setBusy(true);try{await navigate(/^https?:\/\//i.test(address.trim())?address.trim():'https://'+address.trim())}catch(cause){report(String(cause))}finally{setBusy(false)}}
  const action=(action:'back'|'forward'|'reload')=>{if(tab)void request({type:'assistant.browser.action',sessionId:tab.sessionId,action:{action}}).catch(cause=>report(String(cause)))}
  return <aside className="assistant-browser-panel" aria-label="内置浏览器" hidden={!visible}>
    <header><Globe size={15}/><strong title={tab?.title}>{tab?.title || '新标签页'}</strong><button className="icon-button" title="收起浏览器" aria-label="收起浏览器" onClick={close}><X size={16}/></button></header>
    <form className="assistant-browser-address" onSubmit={e=>{e.preventDefault();void go()}}>
      <button type="button" className="icon-button" aria-label="网页后退" disabled={!tab?.canBack} onClick={()=>action('back')}><ArrowLeft size={15}/></button>
      <button type="button" className="icon-button" aria-label="网页前进" disabled={!tab?.canForward} onClick={()=>action('forward')}><ArrowRight size={15}/></button>
      <button type="button" className="icon-button" aria-label="刷新网页" disabled={!tab||busy} onClick={()=>action('reload')}><RotateCw size={15}/></button>
      <input aria-label="网页地址" value={address} placeholder="输入网址，开始浏览" onChange={e=>setAddress(e.target.value)} onFocus={e=>e.target.select()}/>
      <button className="icon-button" aria-label="打开网址" disabled={busy||!address.trim()}><ArrowUpRight size={15}/></button>
    </form>
    <div className="assistant-browser-viewport" ref={slot}>{!tab&&<div className="assistant-browser-empty"><Globe size={30}/><strong>开始浏览</strong><span>输入网址，或让图零零打开网页</span></div>}</div>
    <footer>{busy||tab?.loading?'正在加载…':tab?'网页在应用内运行':'浏览器'}</footer>
  </aside>
}
