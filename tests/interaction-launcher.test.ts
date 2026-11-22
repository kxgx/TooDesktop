import {afterEach,expect,it,vi} from 'vitest'
import {EventEmitter} from 'node:events'
import type {Snapshot} from '../packages/contracts/index.ts'
const fixture=vi.hoisted(()=>({requests:[] as {type:string;hwnd:number}[]}))
vi.mock('electron',()=>({BrowserWindow:class{},screen:{on:vi.fn(),off:vi.fn(),getPrimaryDisplay:()=>({id:1}),getAllDisplays:()=>[{id:1,workArea:{x:0,y:0,width:1920,height:1080}}],getDisplayNearestPoint:()=>({workArea:{x:0,y:0,width:1920,height:1080}}),dipToScreenRect:(_:unknown,r:unknown)=>r}}))
vi.mock('../packages/core/desktop-interaction.ts',()=>({desktopInteraction:()=>({outfitId:'shirt-v1',widget:{enabled:true,position:null},phase:'idle',items:[]})}))
vi.mock('../packages/integrations/native.ts',async()=>{const {EventEmitter}=await import('node:events');return{NativeClient:class extends EventEmitter{async open(){}async request(type:string,args:{hwnd:number}){fixture.requests.push({type,hwnd:args.hwnd});return{}}close(){}}}})
import {InteractionLauncher} from '../apps/desktop/main/interaction-launcher.ts'
class FakeWindow extends EventEmitter{
 destroyed=false;bounds={x:0,y:0,width:400,height:480};webContents={id:0,send:vi.fn(),focus:vi.fn()};show=vi.fn();focus=vi.fn();hide=vi.fn();showInactive=vi.fn();setShape=vi.fn()
 constructor(public id:number){super();this.webContents.id=id}
 isDestroyed(){return this.destroyed}getBounds(){return this.bounds}setBounds(b:typeof this.bounds){this.bounds=b}getNativeWindowHandle(){const b=Buffer.alloc(8);b.writeBigUInt64LE(BigInt(this.id));return b}destroy(){this.destroyed=true;this.emit('closed')}
}
const cleanup:(()=>void)[]=[]
afterEach(()=>{cleanup.splice(0).forEach(f=>f());fixture.requests.length=0})
function setup(load=async()=>{}){
 const windows:FakeWindow[]=[],snapshot={desktop:{profiles:{tuling:{settings:{wallpaperDisplayId:null}}}}} as Snapshot
 const launcher=new InteractionLauncher({core:{snapshot:()=>snapshot} as never,nativePath:'fixture',create:()=>{const win=new FakeWindow(windows.length+1);windows.push(win);return win as never},load,openApp:vi.fn(),failed:vi.fn()})
 cleanup.push(()=>launcher.dispose());launcher.sync(snapshot);return{launcher,windows,snapshot}
}
it('keeps the orb desktop-only and activates one separate typed panel only on explicit open',async()=>{
 const f=setup();await vi.waitFor(()=>expect(f.windows[0]?.showInactive).toHaveBeenCalledOnce());const orb=f.windows[0]
 await f.launcher.action({type:'panel',open:true,tab:'chat'});await vi.waitFor(()=>expect(f.windows[1]?.show).toHaveBeenCalledOnce());const panel=f.windows[1]
 expect(orb.focus).not.toHaveBeenCalled();expect(panel.focus).toHaveBeenCalledOnce();expect(f.launcher.owns(panel.id)).toBe(true)
 expect(fixture.requests.every(r=>r.type==='attach-interaction'&&r.hwnd===orb.id)).toBe(true)
 expect(orb.setShape.mock.calls.at(-1)![0]).toHaveLength(56)
 f.launcher.sync(f.snapshot);await new Promise(r=>setTimeout(r,10));expect(panel.focus).toHaveBeenCalledOnce()
 await f.launcher.action({type:'panel',open:false});await vi.waitFor(()=>expect(panel.hide).toHaveBeenCalled())
 await f.launcher.action({type:'panel',open:true});expect(f.windows).toHaveLength(2)
})
it('does not show or focus a panel when loading suspension cancels its asynchronous creation',async()=>{
 let complete!:()=>void;const gate=new Promise<void>(r=>complete=r);let loads=0
 const f=setup(async()=>{if(++loads===2)await gate});await vi.waitFor(()=>expect(f.windows[0]?.showInactive).toHaveBeenCalledOnce())
 const opening=f.launcher.action({type:'panel',open:true});await vi.waitFor(()=>expect(f.windows).toHaveLength(2));f.launcher.setSuspended(true);complete();await opening
 expect(f.windows[1].show).not.toHaveBeenCalled();expect(f.windows[1].focus).not.toHaveBeenCalled();expect(f.windows[1].hide).toHaveBeenCalled()
})
