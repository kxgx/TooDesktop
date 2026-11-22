import {afterEach,expect,it,vi} from 'vitest'
import {RpsVideoPlayer} from '../apps/desktop/renderer/src/rps-video-player.ts'
class Video extends EventTarget{
 dataset:Record<string,string>;paused=true;muted=true;volume=0;loop=false;seeking=false;videoWidth=1280;videoHeight=720;private time=0;private callbacks=new Map<number,()=>void>();private sequence=0
 constructor(key:string){super();this.dataset={rpsClip:key,visible:'false'}}
 get currentTime(){return this.time}set currentTime(value:number){this.time=value;this.seeking=true}
 play=vi.fn(async()=>{this.paused=false});pause=vi.fn(()=>{this.paused=true})
 requestVideoFrameCallback=(callback:()=>void)=>{this.callbacks.set(++this.sequence,callback);return this.sequence}
 cancelVideoFrameCallback=(id:number)=>this.callbacks.delete(id)
 seeked(){this.seeking=false;this.dispatchEvent(new Event('seeked'))}
 frame(){const callbacks=[...this.callbacks.values()];this.callbacks.clear();for(const fn of callbacks)fn()}
}
const flush=async()=>{for(let i=0;i<6;i++)await Promise.resolve()}
const cleanup:(()=>void)[]=[]
afterEach(()=>{cleanup.splice(0).forEach(f=>f());vi.unstubAllGlobals()})
function fixture(onFrame?:(key:string,timeMs:number)=>void){
 vi.stubGlobal('matchMedia',()=>({matches:false}))
 const idle=new Video('idle'),rock=new Video('rock-win'),paper=new Video('paper-lose'),drawImage=vi.fn(),cover={width:0,height:0,dataset:{visible:'false'},parentElement:{dataset:{}},getContext:()=>({drawImage}),animate:vi.fn(()=>({finished:Promise.resolve(),cancel:vi.fn()}))}
 const player=new RpsVideoPlayer([idle,rock,paper] as unknown as HTMLVideoElement[],cover as unknown as HTMLCanvasElement,42,onFrame);player.prime();cleanup.push(()=>player.dispose());return{player,idle,rock,paper,cover,drawImage}
}
it('drives captions from the visible decoded video time and cancels old clocks on handoff and disposal',async()=>{
 const caption=vi.fn(),f=fixture(caption);await f.player.show('idle');expect(caption).toHaveBeenLastCalledWith('idle',0)
 f.idle.currentTime=3;f.idle.seeked();f.idle.frame();expect(caption).toHaveBeenLastCalledWith('idle',3000)
 const incoming=f.player.show('rock-win',0);await flush();f.rock.frame();await incoming;expect(caption).toHaveBeenLastCalledWith('rock-win',0)
 f.rock.currentTime=4.8;f.rock.seeked();f.rock.frame();expect(caption).toHaveBeenLastCalledWith('rock-win',4800)
 const count=caption.mock.calls.length;f.idle.frame();expect(caption).toHaveBeenCalledTimes(count)
 f.player.dispose();expect(caption).toHaveBeenLastCalledWith('',0);const disposed=caption.mock.calls.length;f.rock.frame();expect(caption).toHaveBeenCalledTimes(disposed)
})
it('keeps the outgoing shot running until both seek and a decoded incoming frame are ready',async()=>{
 const f=fixture();await f.player.show('idle');const change=f.player.show('rock-win',1)
 expect(f.idle.paused).toBe(false);expect(f.idle.dataset.visible).toBe('true');expect(f.rock.dataset.visible).toBe('false');expect(f.rock.muted).toBe(true)
 f.rock.seeked();await flush();expect(f.rock.paused).toBe(false);expect(f.idle.paused).toBe(false);expect(f.drawImage).not.toHaveBeenCalled()
 f.rock.frame();expect(await change).toBe(true);expect(f.drawImage).toHaveBeenCalledWith(f.idle,0,0);expect(f.idle.paused).toBe(true);expect(f.idle.muted).toBe(true);expect(f.rock.dataset.visible).toBe('true');expect(f.rock.muted).toBe(false);expect(f.cover.dataset.visible).toBe('false')
})
it('returns at the matched idle pose and does not rewind its clock for replay',async()=>{
 const f=fixture();const first=f.player.show('rock-win',1);f.rock.seeked();await flush();f.rock.frame();await first
 const returning=f.player.show('idle',7,220);f.idle.seeked();await flush();f.idle.frame();await returning
 f.idle.currentTime=7.6;f.idle.seeked();await f.player.show('idle');expect(f.idle.currentTime).toBe(7.6);expect(f.idle.loop).toBe(true);expect(f.idle.paused).toBe(false)
})
it('discards a late seek/frame from a superseded transition and pauses cancelled players',async()=>{
 const f=fixture();await f.player.show('idle');const stale=f.player.show('rock-win',1),latest=f.player.show('paper-lose',1.167)
 f.rock.seeked();await flush();f.rock.frame();expect(await stale).toBe(false);expect(f.idle.dataset.visible).toBe('true')
 f.paper.seeked();await flush();f.paper.frame();expect(await latest).toBe(true);expect(f.rock.paused).toBe(true);expect(f.rock.dataset.visible).toBe('false');expect(f.paper.dataset.visible).toBe('true');expect(f.cover.parentElement.dataset).toEqual({activeClip:'paper-lose'})
})
it('aborts pending preparation on disposal without publishing a new frame',async()=>{
 const f=fixture();const pending=f.player.show('rock-win',1);f.player.dispose();f.rock.seeked();await flush();f.rock.frame();expect(await pending).toBe(false);expect(f.idle.paused&&f.rock.paused&&f.paper.paused).toBe(true);expect(f.drawImage).not.toHaveBeenCalled()
})
