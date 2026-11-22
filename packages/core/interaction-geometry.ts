import type { DesktopState, InteractionWindowLayout } from '../contracts/index.ts'
type Rect={x:number;y:number;width:number;height:number}
type Display={id:string;primary:boolean;workArea:Rect}
const clamp=(v:number,min:number,max:number)=>Math.max(min,Math.min(v,max))
export function interactionBall(displays:Display[],position:DesktopState['interactionWidget']['position'],preferred?:string|null):Rect {
  const display=displays.find(d=>d.id===position?.displayId)||displays.find(d=>d.id===preferred)||displays.find(d=>d.primary)||displays[0]
  if(!display)throw new Error('没有可用显示器')
  const area=display.workArea,saved=position?.displayId===display.id
  return {x:Math.round(area.x+(saved?position.x:1)*Math.max(0,area.width-56)-(saved?0:24)),y:Math.round(area.y+(saved?position.y:1)*Math.max(0,area.height-56)-(saved?0:24)),width:56,height:56}
}
export function clampBall(ball:Rect,area:Rect):Rect {return {...ball,x:Math.round(clamp(ball.x,area.x,area.x+Math.max(0,area.width-56))),y:Math.round(clamp(ball.y,area.y,area.y+Math.max(0,area.height-56)))}}
export function interactionWindow(ball:Rect,area:Rect,open:boolean,panelHeight=292):{bounds:Rect;layout:InteractionWindowLayout}{
  // Reserve the same transparent canvas for both states. Resizing a transparent HWND
  // on click can stretch its previous 56px bitmap until Chromium paints the menu.
  const width=Math.min(400,area.width),height=Math.min(panelHeight,Math.max(80,area.height-68))
  const menu={x:clamp(ball.x+56-width,area.x,area.x+area.width-width),y:ball.y-area.y>=height+12?ball.y-height-12:clamp(ball.y+68,area.y,area.y+area.height-height),width,height}
  const x=Math.min(ball.x,menu.x),y=Math.min(ball.y,menu.y),bounds={x,y,width:Math.max(ball.x+56,menu.x+width)-x,height:Math.max(ball.y+56,menu.y+height)-y}
  return {bounds,layout:{width:bounds.width,height:bounds.height,ball:{x:ball.x-x,y:ball.y-y},menu:open?{...menu,x:menu.x-x,y:menu.y-y}:null}}
}

// Electron's native region also clips stale compositor frames, before CSS can repaint.
// Horizontal strips enclose the antialiased circle without capturing its square corners.
const circleRows=Array.from({length:56},(_,y)=>{const radius=Math.sqrt(28**2-(y+.5-28)**2),left=Math.floor(28-radius);return {x:left,y,width:Math.ceil(28+radius)-left,height:1}})
export function interactionShape(layout:InteractionWindowLayout):Rect[]{return [...(layout.menu?[layout.menu]:[]),...circleRows.map(row=>({...row,x:row.x+layout.ball.x,y:row.y+layout.ball.y}))]}
export function saveBall(ball:Rect,display:Display):NonNullable<DesktopState['interactionWidget']['position']>{
  const b=clampBall(ball,display.workArea),area=display.workArea
  return {displayId:display.id,x:(b.x-area.x)/Math.max(1,area.width-56),y:(b.y-area.y)/Math.max(1,area.height-56)}
}
