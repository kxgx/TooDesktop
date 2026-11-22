import { BrowserWindow, screen } from 'electron'
import type { Application } from '../../../packages/core/application.ts'
import type { DesktopInteractionState, InteractionUi, Snapshot } from '../../../packages/contracts/index.ts'
import { desktopInteraction } from '../../../packages/core/desktop-interaction.ts'
import { clampBall, interactionBall, interactionShape, interactionWindow, saveBall } from '../../../packages/core/interaction-geometry.ts'
import { NativeClient } from '../../../packages/integrations/native.ts'
/** The process that owns a surface (the desktop host in normal runs, docs/contracts/desktop-host-v1.md). */
const ownerOf=(win:BrowserWindow)=>(win as {ownerPid?:number}).ownerPid??process.pid
/** A desktop host window applies commands asynchronously: wait for them before a native repair. */
const settled=async(win:BrowserWindow)=>{await (win as {flush?():Promise<void>}).flush?.()}
const musicActive=(state?:DesktopInteractionState['music'])=>!!state&&['preparing','playing','waiting','stopping'].includes(state.phase)

type Rect={x:number;y:number;width:number;height:number}
type Options={core:Application;nativePath:string;create(state:DesktopInteractionState,panelOnly?:boolean):BrowserWindow;load(win:BrowserWindow):Promise<void>;openApp():void;failed(error:unknown):void}
export class InteractionLauncher {
  private win?:BrowserWindow
  private panelWin?:BrowserWindow
  private panelOpening?:Promise<void>
  private panelLoaded=false
  private state?:DesktopInteractionState
  private native?:NativeClient
  private opening?:Promise<void>
  private panel=false
  private focusRequested=false
  private tab:'chat'|'interactions'|'idle'='chat'
  private allowed=false
  private loaded=false
  private presented=false
  private disposed=false
  private suspended=false
  private dirty=false
  private positioning=false
  private failed=false
  private ball?:Rect
  private drag?:{cursor:{x:number;y:number};ball:Rect}
  private key=''
  private positionKey=''
  private timer:NodeJS.Timeout
  constructor(private options:Options){
    this.timer=setInterval(()=>{if(this.allowed){this.failed=false;this.sync(this.options.core.snapshot());this.reflow()}},3000)
    screen.on('display-added',this.displaysChanged);screen.on('display-removed',this.displaysChanged);screen.on('display-metrics-changed',this.displaysChanged)
  }
  get window(){return this.win}
  get windows(){return [this.win,this.panelWin].filter((w):w is BrowserWindow=>!!w&&!w.isDestroyed())}
  owns(id:number){return this.windows.some(w=>w.webContents.id===id)}
  setSuspended(value:boolean){if(this.suspended!==value){this.suspended=value;this.sync(this.options.core.snapshot())}}
  private displays(){const primary=screen.getPrimaryDisplay().id;return screen.getAllDisplays().map(d=>({id:String(d.id),primary:d.id===primary,workArea:d.workArea}))}
  private displaysChanged=()=>{this.ball=undefined;this.drag=undefined;this.failed=false;this.sync(this.options.core.snapshot());this.reflow()}
  sync(snapshot:Snapshot){
    if(this.disposed)return
    this.state=desktopInteraction(snapshot)
    const musical=musicActive(this.state.music)
    const allowed=!this.suspended&&(!!this.state.outfitId||!!this.state.music?.invitation||musical)&&this.state.widget.enabled&&(musical||!['preparing','running','restoring'].includes(this.state.phase))
    const positionKey=JSON.stringify(this.state.widget.position),visibleChanged=this.allowed!==allowed,positionChanged=positionKey!==this.positionKey||!this.ball
    this.allowed=allowed
    if(!this.drag&&(!this.ball||positionKey!==this.positionKey))this.ball=interactionBall(this.displays(),this.state.widget.position,snapshot.desktop.profiles.tuling.settings.wallpaperDisplayId)
    this.positionKey=positionKey
    if(!allowed){this.panel=false;this.focusRequested=false;this.drag=undefined;this.hide()}
    const key=JSON.stringify(this.state)
    if(key!==this.key){this.key=key;this.publish()}
    if(allowed)this.reflow()
    if(allowed&&positionChanged)this.reflow()
    if(allowed&&(!this.win||visibleChanged))void this.ensureWindow().then(()=>this.reflow()).catch(error=>this.report(error))
  }
  private async ensureWindow(){
    if(this.win&&!this.win.isDestroyed())return
    if(this.opening)return this.opening
    this.opening=(async()=>{
      const win=this.options.create(this.state!);this.win=win;this.loaded=false;this.presented=false
      win.once('closed',()=>{if(this.win===win){this.win=undefined;this.loaded=false;this.presented=false}})
      await this.options.load(win)
      if(this.disposed||win.isDestroyed())return
      this.loaded=true;this.publish()
    })().finally(()=>{this.opening=undefined})
    return this.opening
  }
  private async ensurePanel(){
    if(this.panelWin&&!this.panelWin.isDestroyed()&&this.panelLoaded)return
    if(this.panelOpening)return this.panelOpening
    this.panelOpening=(async()=>{
      const win=this.options.create(this.state!,true);this.panelWin=win;this.panelLoaded=false
      win.on('blur',()=>{if(this.panel){this.panel=false;this.focusRequested=false;win.hide();this.publish();this.reflow()}})
      win.once('closed',()=>{if(this.panelWin===win){this.panelWin=undefined;this.panelLoaded=false;this.panel=false;this.publish()}})
      await this.options.load(win)
      if(this.disposed||win.isDestroyed())return
      this.panelLoaded=true;this.reflow()
    })().finally(()=>{this.panelOpening=undefined})
    return this.panelOpening
  }
  private hide(){this.presented=false;for(const win of this.windows)win.hide()}
  private report(error:unknown){if(!this.failed&&!this.disposed)this.options.failed(error);this.failed=true;this.hide()}
  private async client(){
    if(this.native)return this.native
    const native=new NativeClient(this.options.nativePath,'pipe');this.native=native
    native.on('fault',error=>this.report(error));native.on('closed',()=>{if(this.native===native){this.native=undefined;if(!this.disposed)this.report(new Error('桌面悬浮球连接已断开'))}})
    try{await native.open();return native}catch(error){this.native=undefined;native.close();throw error}
  }
  private geometry(){
    const ball=this.ball!,display=screen.getDisplayNearestPoint({x:ball.x+28,y:ball.y+28})
    this.ball=clampBall(ball,display.workArea)
    const prompt=!!this.state?.music?.invitation&&!this.panel
    const result=interactionWindow(this.ball,display.workArea,this.panel||prompt,480)
    result.layout.tab=this.tab
    if(prompt&&result.layout.menu){const m=result.layout.menu,old=m.height;m.height=Math.min(128,m.height);if(m.y<result.layout.ball.y)m.y+=old-m.height;result.layout.prompt=true}
    return result
  }
  publish(){
    if(!this.win||this.win.isDestroyed()||!this.loaded||!this.state||!this.ball)return
    const {layout}=this.geometry()
    this.win.webContents.send('too:event',{type:'interaction',state:this.state})
    this.win.webContents.send('too:event',{type:'interaction-window',layout:{...layout,panelOpen:this.panel,menu:this.panel?null:layout.menu}})
    if(this.panelWin&&!this.panelWin.isDestroyed()&&this.panelLoaded){
      const menu=this.panel&&layout.menu?{...layout.menu,x:0,y:0}:null
      this.panelWin.webContents.send('too:event',{type:'interaction',state:this.state})
      this.panelWin.webContents.send('too:event',{type:'interaction-window',layout:{...layout,ball:{x:-100,y:-100},width:layout.menu?.width||400,height:layout.menu?.height||480,menu,panelOpen:this.panel}})
    }
  }
  private reflow(){
    this.dirty=true
    if(this.drag)return   // the native drag owns the window position; dragNative reflows when it ends
    if(this.positioning||!this.allowed||!this.loaded||this.disposed||this.failed)return
    this.positioning=true
    void (async()=>{
      while(this.dirty&&this.allowed&&!this.disposed&&this.win&&!this.win.isDestroyed()){
        this.dirty=false
        const win=this.win,{bounds,layout}=this.geometry(),native=await this.client()
        if(!this.allowed||this.disposed||win.isDestroyed())break
        const hwnd=Number(win.getNativeWindowHandle().readBigUInt64LE())
        this.publish()
        const rect=screen.dipToScreenRect(null,bounds)
        await native.request('attach-interaction',{hwnd,ownerPid:ownerOf(win),rect,show:true})
        if(!this.allowed||this.disposed||win.isDestroyed()){this.hide();break}
        // Bound input to the menu and orb; transparent gaps do not capture desktop clicks.
        win.setShape(interactionShape({...layout,menu:this.panel?null:layout.menu}))
        if(!this.presented){
          // SWP_SHOWWINDOW alone leaves Chromium's compositor unpublished. Attach before
          // Electron show, then repair its top-level coordinates in the desktop parent's space.
          this.presented=true;win.showInactive();await settled(win)
          await native.request('attach-interaction',{hwnd,ownerPid:ownerOf(win),rect,show:true})
          if(!this.allowed||this.disposed||win.isDestroyed()){this.hide();break}
        }
        const panel=this.panelWin
        if(this.panel&&layout.menu&&panel&&!panel.isDestroyed()&&this.panelLoaded){
          const m=layout.menu,next={x:bounds.x+m.x,y:bounds.y+m.y,width:m.width,height:m.height}
          if(JSON.stringify(panel.getBounds())!==JSON.stringify(next))panel.setBounds(next)
          if(this.focusRequested){this.focusRequested=false;panel.show();panel.focus();panel.webContents.focus()}
        }else if(panel&&!panel.isDestroyed())panel.hide()
      }
    })().catch(error=>this.report(error)).finally(()=>{this.positioning=false;if(this.dirty&&this.allowed&&!this.failed)this.reflow()})
  }
  async action(action:InteractionUi){
    if(this.disposed||!this.allowed)throw new Error('当前桌面不可进行互动')
    if(action.type==='open-app'){this.panel=false;this.reflow();this.options.openApp();return}
    if(action.type==='panel'){this.panel=action.open;this.focusRequested=action.open;if(action.tab)this.tab=action.tab;if(action.open)await this.ensurePanel();this.publish();this.reflow();return}
    if(action.type==='drag-start')return this.dragNative()
    // drag-update / drag-end: nothing to do — the native drag follows the cursor by itself and ends with the button.
  }
  /**
   * Dragging the orb: the native helper moves the window once per display refresh until the button is released
   * (no message per mouse move), then the final place is saved. A press without movement stays a click.
   */
  private async dragNative(){
    const win=this.win
    if(this.panel||!this.ball||this.drag||!win||win.isDestroyed()||!this.presented)return
    const start={...this.ball},display=screen.getDisplayMatching(start)
    this.drag={cursor:screen.getCursorScreenPoint(),ball:start}
    try{
      const native=await this.client()
      const result=await native.request('drag-interaction',{hwnd:Number(win.getNativeWindowHandle().readBigUInt64LE()),ownerPid:ownerOf(win),ball:screen.dipToScreenRect(null,start),threshold:Math.round(4*display.scaleFactor)}) as {moved:boolean;ball:{x:number;y:number;width:number;height:number}}
      if(!result.moved||this.disposed)return
      const moved=screen.screenToDipRect(null,result.ball),target=screen.getDisplayMatching(moved)
      this.ball=clampBall({...start,x:moved.x,y:moved.y},target.workArea)
      const reply=await this.options.core.request({type:'desktop.interaction.widget',patch:{position:saveBall(this.ball,{id:String(target.id),primary:false,workArea:target.workArea})}})
      if(!reply.ok)throw new Error(reply.error)
    }finally{this.drag=undefined;this.reflow()}
  }
  async inspect(){
    if(!this.win||this.win.isDestroyed())throw new Error('悬浮球尚未创建')
    const native=await (await this.client()).request('inspect-window',{hwnd:Number(this.win.getNativeWindowHandle().readBigUInt64LE())}) as Record<string,unknown>
    return {...native,expectedRect:screen.dipToScreenRect(null,this.geometry().bounds),expectedBall:screen.dipToScreenRect(null,this.ball!)}
  }
  dispose(){this.disposed=true;clearInterval(this.timer);screen.off('display-added',this.displaysChanged);screen.off('display-removed',this.displaysChanged);screen.off('display-metrics-changed',this.displaysChanged);for(const win of this.windows)win.destroy();this.native?.close()}
}
