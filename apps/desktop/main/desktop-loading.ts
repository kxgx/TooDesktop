import { screen, type BrowserWindow, type Rectangle } from 'electron'
import type { WallpaperDisplay } from '../../../packages/contracts/index.ts'
import type { DesktopLoadingPort } from '../../../packages/core/desktop-loading.ts'
import { NativeClient } from '../../../packages/integrations/native.ts'

type Entry = { key:string; win:BrowserWindow; rect:Rectangle; ready:Promise<void>; reject(error:Error):void; loaded:boolean; shown:boolean; attaching?:Promise<void> }
type Options = {
  nativePath:string
  create(bounds:Rectangle, ready:(error?:Error)=>void):BrowserWindow
  load(win:BrowserWindow):Promise<void>
  failed(error:unknown):void
  visibility?(visible:boolean):void
}

// A reference-counted presentation layer, never a second playback scheduler.
// Nested startup/apply and late cancellation cannot dismiss another operation's cover.
export class DesktopLoadingController implements DesktopLoadingPort {
  private entries = new Map<string,Entry>()
  private leases = new Map<symbol,Set<string>>()
  private native?:NativeClient
  private connecting?:Promise<NativeClient>
  private timer?:NodeJS.Timeout
  private refreshing=false
  private disposed=false
  private visible=false
  constructor(private options:Options) {}
  get windows(){return [...this.entries.values()].map(e=>e.win)}
  private needed(key:string){return !this.disposed&&[...this.leases.values()].some(keys=>keys.has(key))}
  async begin(displays?:WallpaperDisplay[],signal?:AbortSignal):Promise<()=>void> {
    if(this.disposed||signal?.aborted)return ()=>{}
    const selected=displays?.length?displays:[{id:String(screen.getPrimaryDisplay().id),bounds:screen.getPrimaryDisplay().bounds}]
    const targets=selected.map(d=>({key:JSON.stringify([d.id,d.bounds]),bounds:d.bounds,rect:screen.dipToScreenRect(null,d.bounds)}))
    const token=Symbol('desktop-loading')
    this.leases.set(token,new Set(targets.map(t=>t.key)))
    this.publishVisibility()
    const release=()=>{signal?.removeEventListener('abort',release);if(!this.leases.delete(token))return;this.prune()}
    signal?.addEventListener('abort',release,{once:true})
    try {
      const entries=targets.map(t=>this.entries.get(t.key)||this.create(t))
      await Promise.all(entries.map(async entry=>{await entry.ready;entry.loaded=true;if(this.needed(entry.key))await this.attach(entry)}))
      if(!this.leases.has(token))return ()=>{}
      if(!this.timer)this.timer=setInterval(()=>void this.refresh(),200)
      return release
    } catch(error) {
      const cancelled=signal?.aborted||this.disposed
      release()
      if(!cancelled)this.options.failed(error)
      // A presentation failure must not strand playback or mutate its rollback semantics.
      return ()=>{}
    }
  }
  private create(target:{key:string;bounds:Rectangle;rect:Rectangle}):Entry {
    let yes!:()=>void,no!:(error:Error)=>void
    const ready=new Promise<void>((resolve,reject)=>{yes=resolve;no=reject})
    const timer=setTimeout(()=>no(new Error('桌面 loading 画面准备超时')),15000)
    const win=this.options.create(target.bounds,error=>error?no(error):yes())
    win.setIgnoreMouseEvents(true)
    const entry:Entry={key:target.key,win,rect:target.rect,ready:ready.finally(()=>clearTimeout(timer)),reject:no,loaded:false,shown:false}
    this.entries.set(target.key,entry)
    win.once('closed',()=>{no(new Error('桌面 loading 窗口已关闭'));if(this.entries.get(entry.key)===entry)this.entries.delete(entry.key)})
    void this.options.load(win).catch(error=>no(error instanceof Error?error:new Error(String(error))))
    return entry
  }
  private async client():Promise<NativeClient> {
    if(this.connecting)return this.connecting
    if(this.native)return this.native
    const native=new NativeClient(this.options.nativePath,'pipe');this.native=native
    native.on('fault',error=>{if(!this.disposed&&this.entries.size)this.options.failed(error)})
    native.on('closed',()=>{if(this.native===native)this.native=undefined})
    this.connecting=native.open().then(()=>native).catch(error=>{this.native=undefined;native.close();throw error}).finally(()=>this.connecting=undefined)
    return this.connecting
  }
  private async attach(entry:Entry) {
    if(entry.attaching)return entry.attaching
    entry.attaching=(async()=>{
      const native=await this.client()
      if(!this.needed(entry.key)||entry.win.isDestroyed())return
      // The desktop host owns the window in normal runs (docs/contracts/desktop-host-v1.md).
      const fields={hwnd:Number(entry.win.getNativeWindowHandle().readBigUInt64LE()),ownerPid:(entry.win as {ownerPid?:number}).ownerPid??process.pid,rect:entry.rect}
      await native.request('attach-desktop-loading',fields)
      if(!entry.shown&&this.needed(entry.key)&&!entry.win.isDestroyed()){
        // Chromium must publish its compositor to Windows after desktop parenting.
        // Its show can reapply top-level coordinates; immediately repair them natively.
        entry.shown=true;entry.win.showInactive();await (entry.win as {flush?():Promise<void>}).flush?.()
        await native.request('attach-desktop-loading',fields)
      }
    })().finally(()=>entry.attaching=undefined)
    return entry.attaching
  }
  private async refresh() {
    if(this.refreshing||this.disposed)return
    this.refreshing=true
    try {
      for(const entry of this.entries.values())if(entry.loaded&&this.needed(entry.key))await this.attach(entry)
    } catch(error) {
      if(!this.disposed&&this.entries.size){this.options.failed(error);this.leases.clear();this.prune()}
    } finally {this.refreshing=false}
  }
  private prune() {
    for(const [key,entry] of this.entries)if(!this.needed(key)){this.entries.delete(key);entry.reject(new Error('桌面 loading 已结束'));if(!entry.win.isDestroyed())entry.win.destroy()}
    if(!this.entries.size){clearInterval(this.timer);this.timer=undefined}
    this.publishVisibility()
  }
  private publishVisibility(){const visible=!this.disposed&&this.leases.size>0;if(visible!==this.visible){this.visible=visible;this.options.visibility?.(visible)}}
  async inspect(){
    const native=await this.client()
    return Promise.all([...this.entries.values()].map(async e=>({...await native.request('inspect-window',{hwnd:Number(e.win.getNativeWindowHandle().readBigUInt64LE())}) as Record<string,unknown>,expectedRect:e.rect})))
  }
  dispose(){this.disposed=true;this.leases.clear();this.prune();this.native?.close()}
}
