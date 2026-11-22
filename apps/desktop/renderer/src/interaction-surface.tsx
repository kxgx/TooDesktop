import { useEffect, useRef, useState } from 'react'
import type { DesktopInteractionState, InteractionUi, InteractionWindowLayout } from '../../../../packages/contracts/index.ts'
import {MusicPrompt,musicActive} from './music-mode.tsx'
import { IdleMenu, InteractionMenu } from './interaction-menu.tsx'
import { useAppearance } from './appearance.ts'
import orbPortrait from '../../../../resources/branding/icon-256.png'
import {useCompanion} from './companion-audio.ts'
import {CompanionChat} from './companion-chat.tsx'
import './companion.css'

export function InteractionSurface({initial,panelOnly=false}:{initial:DesktopInteractionState;panelOnly?:boolean}){
  useAppearance()
  const companion=useCompanion('orb',!panelOnly)
  const [state,setState]=useState(initial),[layout,setLayout]=useState<InteractionWindowLayout>({width:56,height:56,ball:{x:0,y:0},menu:null}),[pending,setPending]=useState(false),[error,setError]=useState('')
  const drag=useRef<{x:number;y:number;moved:boolean}|null>(null),opened=!!layout.panelOpen||!!layout.menu&&!layout.prompt
  const musical=!!state.music?.invitation||musicActive(state.music),talking=companion.state?.phase==='speaking'&&companion.state.speech?.target==='orb',tab=layout.tab==='interactions'||layout.tab==='idle'?layout.tab:'chat',chat=tab==='chat'
  const orbMode=state.music?.phase==='playing'?'playing':musicActive(state.music)?'waiting':state.music?.invitation?'invitation':'idle'
  const ui=async(action:InteractionUi)=>{const reply=await window.too.interactionUi(action);if(!reply.ok)setError(reply.error)}
  useEffect(()=>{
    document.body.classList.add('interaction-surface');document.documentElement.classList.add('interaction-surface')
    const unsubscribe=window.too.subscribe(event=>{if(event.type==='interaction')setState(event.state);if(event.type==='interaction-window')setLayout(event.layout)})
    void window.too.request({type:'desktop.interaction.status'}).then(reply=>{if(reply.ok)setState(reply.data as DesktopInteractionState);else setError(reply.error)})
    const escape=(e:KeyboardEvent)=>{if(e.key==='Escape')void ui({type:'panel',open:false})}
    window.addEventListener('keydown',escape)
    return()=>{unsubscribe();window.removeEventListener('keydown',escape)}
  },[])
  async function trigger(eventId:string){
    if(!state.outfitId||pending)return
    setPending(true);setError('')
    try{const reply=await window.too.request({type:'desktop.interaction.trigger',outfitId:state.outfitId,eventId});if(!reply.ok){setError(reply.error);await ui({type:'panel',open:true})}}catch(e){setError(String(e));await ui({type:'panel',open:true})}finally{setPending(false)}
  }
  async function idle(assetId:string){
    if(!state.outfitId||pending)return
    setPending(true);setError('')
    try{const reply=await window.too.request({type:'desktop.interaction.idle',outfitId:state.outfitId,assetId});if(!reply.ok)setError(reply.error)}catch(e){setError(String(e))}finally{setPending(false)}
  }
  async function game(){if(pending)return;setPending(true);setError('');try{const reply=await window.too.request({type:'rps.start'});if(!reply.ok){setError(reply.error);await ui({type:'panel',open:true})}}catch(e){setError(String(e))}finally{setPending(false)}}
  function end(e:React.PointerEvent<HTMLButtonElement>,cancel=false){
    const previous=drag.current;if(!previous)return;drag.current=null
    if(e.currentTarget.hasPointerCapture(e.pointerId))e.currentTarget.releasePointerCapture(e.pointerId)
    void ui({type:'drag-end'}).then(()=>{if(!cancel&&!previous.moved)void ui({type:'panel',open:!opened})})
  }
  return <div className="interaction-widget" ref={companion.level as React.RefObject<HTMLDivElement>}>
    {layout.menu&&<div className="companion-popover" style={{position:'absolute',left:layout.menu.x,top:layout.menu.y,width:layout.menu.width,height:layout.menu.height}}>{layout.prompt&&state.music?<MusicPrompt compact state={state.music} pending={pending} request={async command=>{setPending(true);try{const r=await window.too.request(command);if(!r.ok){setError(r.error);throw Error(r.error)}return r.data}finally{setPending(false)}}}/>:<><header className="companion-tabs"><strong>图零零</strong><button aria-pressed={chat} onClick={()=>void ui({type:'panel',open:true,tab:'chat'})}>聊聊</button><button aria-pressed={tab==='interactions'} onClick={()=>void ui({type:'panel',open:true,tab:'interactions'})}>互动</button><button aria-pressed={tab==='idle'} onClick={()=>void ui({type:'panel',open:true,tab:'idle'})}>待机</button><button aria-label="关闭图零零面板" onClick={()=>void ui({type:'panel',open:false})}>×</button></header><CompanionChat state={companion.state} open={opened&&chat} onState={companion.setState} unlock={companion.unlock}/><div className="companion-interactions" hidden={tab!=='interactions'}><InteractionMenu state={state} pending={pending} onTrigger={id=>void trigger(id)} onGame={()=>void game()} onClose={()=>void ui({type:'panel',open:false})}/></div><div className="companion-interactions" hidden={tab!=='idle'}><IdleMenu state={state} pending={pending} onPlay={id=>void idle(id)} onClose={()=>void ui({type:'panel',open:false})}/></div><div className="interaction-widget-tools"><button onClick={()=>void ui({type:'open-app'})}>打开 TooDesktop</button><button onClick={()=>void window.too.request({type:'desktop.interaction.widget',patch:{enabled:false}})}>隐藏悬浮球</button></div>
      {error&&<div className="interaction-widget-error" role="alert"><p>{error}</p><div><button onClick={()=>void window.too.request({type:'app.copy-diagnostics'})}>复制诊断</button><button onClick={()=>setError('')}>关闭</button></div></div>}
    </>}</div>}
    {!panelOnly&&<button className="interaction-orb" data-mode={orbMode} data-speaking={talking} style={{left:layout.ball.x,top:layout.ball.y}} aria-label="图零零桌面互动" title={talking?'图零零正在说话 · 点击打开':'和图零零聊聊 · 点击打开 · 拖动调整位置'} aria-expanded={opened} onDragStart={e=>e.preventDefault()} onKeyDown={e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();void ui({type:'panel',open:!opened})}}}
      onPointerDown={e=>{if(e.button!==0||opened)return;drag.current={x:e.screenX,y:e.screenY,moved:false};e.currentTarget.setPointerCapture(e.pointerId);void ui({type:'drag-start'})}}
      onPointerMove={e=>{if(drag.current&&Math.hypot(e.screenX-drag.current.x,e.screenY-drag.current.y)>4)drag.current.moved=true /* the native helper moves the orb; this only tells a drag from a click */}}
      onPointerUp={e=>{if(opened){void ui({type:'panel',open:false});return}end(e)}} onPointerCancel={e=>end(e,true)}>
        <span className="orb-core"><img src={orbPortrait} alt="" draggable={false}/></span>
        <svg className="orb-rim" viewBox="0 0 56 56" aria-hidden="true"><circle className="orb-track" cx="28" cy="28" r="25.5"/><circle className="orb-brand-arc" cx="28" cy="28" r="25.5"/><circle className="orb-status-ring" cx="28" cy="28" r="25.5"/></svg>
      </button>}
  </div>
}
