import { desktopRegion } from './coordinates.ts'
import type { DesktopLayout, ForceFieldAction } from '../contracts/index.ts'

export const forceFieldNames = { directional: '定向推力', attract: '向心吸引', repel: '向外排斥' } as const
export type CompiledField = ReturnType<typeof compileField>
// Coordinates are pixels relative to the virtual desktop, shared with icon poses.
export function compileField(action: ForceFieldAction, desktop: DesktopLayout) {
  const r = desktopRegion(action, desktop), w = desktop.bounds.width, h = desktop.bounds.height
  return { action, left:r.x*w, top:r.y*h, width:r.width*w, height:r.height*h,
    cx:(r.x+r.width*action.center.x)*w, cy:(r.y+r.height*action.center.y)*h,
    dx:Math.cos(action.angleDeg*Math.PI/180), dy:Math.sin(action.angleDeg*Math.PI/180),
    core:Math.max(16,Math.min(r.width*w,r.height*h)*.15) }
}
const smooth = (v:number) => { const t=Math.max(0,Math.min(1,v)); return t*t*(3-2*t) }
// No allocations in the per-body / per-field loop. Acceleration uses screen heights/s².
export function fieldWeight(f:CompiledField,x:number,y:number) {
  const u=(x-f.left)/f.width, v=(y-f.top)/f.height
  if(u<0||u>1||v<0||v>1)return 0
  const edge=f.action.shape==='ellipse'?1-Math.hypot(u*2-1,v*2-1):2*Math.min(u,1-u,v,1-v)
  if(edge<0)return 0
  return f.action.feather===0?1:smooth(edge/f.action.feather)
}
export function fieldVector(f:CompiledField,x:number,y:number,out:{x:number;y:number;damping:number}) {
  const weight=fieldWeight(f,x,y)*f.action.strength
  out.x=0;out.y=0;out.damping=0
  if(!weight)return out
  if(f.action.forceType==='directional'){out.x=f.dx*weight;out.y=f.dy*weight;return out}
  const dx=x-f.cx,dy=y-f.cy,distance=Math.hypot(dx,dy),sign=f.action.forceType==='attract'?-1:1
  // A finite, linear core eliminates the point singularity, retaining a true equilibrium.
  const scale=weight*sign/Math.max(f.core,distance)
  out.x=dx*scale;out.y=dy*scale
  if(sign<0)out.damping=f.action.damping*fieldWeight(f,x,y)*smooth(1-distance/(f.core*4))
  return out
}
