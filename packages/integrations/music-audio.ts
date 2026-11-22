import {EventEmitter} from 'node:events'
import {z} from 'zod'
import {NativeClient} from './native.ts'
import type {MusicFrame} from '../contracts/index.ts'
const frame=z.object({sequence:z.number().int().nonnegative(),rms:z.number().finite().min(0).max(1),bass:z.number().finite().min(0).max(2),peak:z.number().finite().min(0).max(1),external:z.boolean(),song:z.string().max(240),artist:z.string().max(200),source:z.string().max(240),mediaMusic:z.boolean()})
export class MusicAudio extends EventEmitter {
 private client?:NativeClient;private wanted=false;private disposed=false;private retry?:NodeJS.Timeout;private epoch=0
 constructor(private executable:string){super()}
 async start(){
  this.wanted=true;if(this.client||this.disposed)return
  const generation=++this.epoch,native=new NativeClient(this.executable,'pipe');this.client=native
  native.on('audio-frame',value=>{const r=frame.safeParse(value);if(r.success&&this.client===native)this.emit('frame',r.data as MusicFrame)})
  native.on('audio-state',value=>{if(this.client===native)this.emit('state',value.status==='ready'?'ready':'unavailable',typeof value.error==='string'?value.error.slice(0,600):undefined)})
  const failed=()=>{if(this.client!==native)return;this.client=undefined;native.close();this.emit('state','unavailable','系统音频监测连接中断');if(this.wanted&&!this.disposed){clearTimeout(this.retry);this.retry=setTimeout(()=>void this.start(),3000)}}
  native.on('fault',failed);native.on('closed',failed)
  try{await native.open();if(this.disposed||!this.wanted||generation!==this.epoch){native.close();return}await native.request('audio-start',{ownerPid:process.pid})}catch{failed()}
 }
 stop(){this.wanted=false;this.epoch++;clearTimeout(this.retry);const native=this.client;this.client=undefined;native?.close()}
 close(){this.disposed=true;this.stop();this.removeAllListeners()}
}
