import type { MusicPulse } from '../contracts/index.ts'

export const musicWaveformBars=65
const half=(musicWaveformBars+1)/2
const clamp=(n:number,min:number,max:number)=>Math.max(min,Math.min(max,n))

// Mirrored recent loudness, not invented frequency bins. Each new captured frame
// enters once; interpolation and release reuse the desktop compositor clock.
export class MusicWaveform {
  private history=new Float32Array(half)
  private values=new Float32Array(musicWaveformBars)
  private head=0
  private sequence=-1
  private ceiling=.08
  step(pulse:MusicPulse,delta:number):Float32Array {
    const audible=pulse.playing&&pulse.level>0,dt=clamp(delta,0,.04)
    this.ceiling=Math.max(.04,audible?pulse.level:0,this.ceiling*Math.exp(-dt*.3))
    if(pulse.sequence!==this.sequence){
      this.sequence=pulse.sequence
      this.head=(this.head+1)%half
      this.history[this.head]=audible?Math.pow(clamp(pulse.level/this.ceiling,0,1),.8)*.9:0
    }
    for(let i=0;i<musicWaveformBars;i++){
      const age=Math.abs(i-(half-1)),sample=this.history[(this.head-age+half)%half]
      const target=audible?sample*(1-age/(half-1)*.55):0
      const rate=target>this.values[i]?22:8
      const value=this.values[i]+(target-this.values[i])*(1-Math.exp(-rate*dt))
      this.values[i]=value<.0005?0:value
    }
    return this.values
  }
}

type Rect={x:number;y:number;width:number;height:number}
export function musicWaveformRect(target:Rect,bounds:{x:number;y:number},displays:{bounds:Rect;workArea:Rect}[]):Rect {
  const display=displays.find(d=>target.x+target.width/2>=d.bounds.x&&target.x+target.width/2<d.bounds.x+d.bounds.width&&target.y+target.height/2>=d.bounds.y&&target.y+target.height/2<d.bounds.y+d.bounds.height)
  const area=display?.workArea||target
  const left=Math.max(target.x,area.x),top=Math.max(target.y,area.y)
  const right=Math.min(target.x+target.width,area.x+area.width),bottom=Math.min(target.y+target.height,area.y+area.height)
  const width=Math.min(960,Math.max(1,right-left)*.56),height=Math.min(72,Math.max(36,target.height*.055),Math.max(1,bottom-top)*.2)
  const margin=Math.min(20,Math.max(0,(bottom-top-height)*.08))
  return {x:left+(right-left-width)/2-bounds.x,y:bottom-height-margin-bounds.y,width,height}
}
