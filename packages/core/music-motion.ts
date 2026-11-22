import type { MusicPulse } from '../contracts/index.ts'

type Rect = { x:number; y:number; width:number; height:number }
export type MusicAnchor = Rect & { target:Rect|null; top:number; bottom:number; largestImage:number; smallestImage:number; widthLimit:number }
export type MusicMotion = { amount:number; lift:number; strain:number }
export type MusicPose = { x:number; y:number; rotation:number; scaleX:number; scaleY:number }
const clamp = (n:number,min:number,max:number) => Math.max(min,Math.min(max,n))

// One audio-driven vertical spring. A display's grid translates together so dense
// rows retain their spacing; only the icon image deforms, keeping labels readable.
export class MusicDance {
  private amount=0
  private velocity=0
  private lift=0
  private paintedLift=0
  private previous=0
  private sequence=-1
  private strain=0
  private strainVelocity=0
  step(pulse:MusicPulse,delta:number):MusicMotion {
    const dt=clamp(delta,0,.1), level=pulse.playing?clamp(pulse.level,0,1):0
    const target=Math.min(1,Math.sqrt(level)*2.8)
    if(pulse.sequence!==this.sequence){
      this.sequence=pulse.sequence
      const rise=Math.max(0,level-this.previous)
      if(pulse.playing)this.velocity=Math.max(-26,this.velocity-Math.max(clamp(pulse.strength,0,1)*20,Math.min(16,rise*64)))
      this.previous=level
    }
    // Audio arrives at ~30Hz; impulses change velocity, never the painted shape.
    // Small integration steps keep the response stable on 60/120/144Hz displays.
    const steps=Math.max(1,Math.ceil(dt*240)),h=dt/steps
    for(let i=0;i<steps;i++){
      this.velocity+=(-80*this.lift-8.5*this.velocity)*h
      this.lift+=this.velocity*h
      this.paintedLift+=(this.lift-this.paintedLift)*(1-Math.exp(-10*h))
      const shape=clamp((-this.lift*.42-this.velocity*.075)*1.2,-.42,.55)
      this.strainVelocity+=(324*(shape-this.strain)-28.8*this.strainVelocity)*h
      this.strain+=this.strainVelocity*h
    }
    this.amount+=(target-this.amount)*(1-Math.exp(-8*dt))
    if(!target&&this.amount<.001&&Math.abs(this.velocity)<.01&&Math.abs(this.lift)<.001&&Math.abs(this.paintedLift)<.001&&Math.abs(this.strain)<.001&&Math.abs(this.strainVelocity)<.01){this.amount=0;this.velocity=0;this.lift=0;this.paintedLift=0;this.strain=0;this.strainVelocity=0}
    return {amount:this.amount,lift:this.paintedLift*90,strain:clamp(this.strain,-.42,.55)}
  }
}

export function musicAnchors(icons:(Rect&{imageSize?:number})[],bounds:{x:number;y:number},targets:Rect[]):MusicAnchor[] {
  const groups=new Map<Rect,{top:number;bottom:number;largestImage:number;smallestImage:number;widthLimit:number}>()
  const placed=icons.map(icon=>{
    const x=icon.x+bounds.x,y=icon.y+bounds.y
    const target=targets.find(t=>x+icon.width/2>=t.x&&x+icon.width/2<t.x+t.width&&y+icon.height/2>=t.y&&y+icon.height/2<t.y+t.height)||null
    const image=icon.imageSize||Math.min(icon.width,icon.height*.6)
    if(target){const group=groups.get(target)||{top:-Infinity,bottom:Infinity,largestImage:0,smallestImage:Infinity,widthLimit:Infinity};group.top=Math.max(group.top,target.y-y);group.bottom=Math.min(group.bottom,target.y+target.height-y-icon.height);group.largestImage=Math.max(group.largestImage,image);group.smallestImage=Math.min(group.smallestImage,image);group.widthLimit=Math.min(group.widthLimit,icon.width/image);groups.set(target,group)}
    return {...icon,x,y,target}
  })
  return placed.map(icon=>({...icon,...(icon.target?groups.get(icon.target)!:{top:0,bottom:0,largestImage:1,smallestImage:1,widthLimit:1})}))
}

export function musicPose(anchor:MusicAnchor,motion:MusicMotion):MusicPose {
  const t=anchor.target,a=motion.amount
  if(!t||a===0&&motion.lift===0&&motion.strain===0)return {x:0,y:0,rotation:0,scaleX:1,scaleY:1}
  const strain=Math.min(motion.strain,Math.max(0,(anchor.bottom-anchor.top)/anchor.largestImage))
  const scaleY=1+strain,scaleX=Math.min(anchor.widthLimit,1/Math.sqrt(scaleY))
  const top=anchor.top+strain*(strain>=0?anchor.largestImage:anchor.smallestImage)
  const base=Math.min(56,Math.max(0,anchor.bottom))*a
  const rest=clamp(0,top,anchor.bottom),desired=base+motion.lift
  const room=desired<rest?rest-top:anchor.bottom-rest
  // Ease into the available work area instead of hitting a hard positional clamp.
  const y=room>0?rest+room*Math.tanh((desired-rest)/room):rest
  return {
    x:0,y:top<=anchor.bottom?y:0,
    rotation:0,scaleX,scaleY
  }
}
