import{expect,it,vi}from'vitest'
import{LivelyBackend,type WallpaperPlan}from'../packages/integrations/lively.ts'

function fixture(media:{width:number;height:number}|undefined,ready=true){
 const backend=new LivelyBackend('unused','unused'),calls:string[][]=[]
 const plan:WallpaperPlan={layout:'per',fit:'cover',monitors:[1],targets:[{path:'owned-video',monitor:1}],group:{id:'owned-group',media:[{path:'owned-video',kind:'video'}],geometry:[]}}
 const port=backend as unknown as {pid:number;outfit:unknown;ensure:()=>Promise<void>;isPrepared:()=>Promise<boolean>;command:(args:string[])=>Promise<void>;waitForEmptyLayout:()=>Promise<void>;releaseOutfit:()=>Promise<void>;prepareOutfit:(p:WallpaperPlan)=>Promise<WallpaperPlan>;waitForPerLayout:()=>Promise<void>}
 port.pid=process.pid;port.ensure=async()=>{};port.isPrepared=async()=>false;port.command=async args=>{calls.push(args)};port.waitForEmptyLayout=async()=>{};port.releaseOutfit=async()=>{};port.waitForPerLayout=async()=>{}
 const wait=vi.fn(async()=>{});port.prepareOutfit=async p=>{port.outfit={expected:1,wait,inspect:()=>({expected:1,ready,version:2,selection:3,clients:[{slot:0,media}]})};return p}
 return{backend,plan,calls,wait}
}
it('uses current owned decoded-frame receipts instead of a failing optional CLI screenshot for grouped wallpapers',async()=>{
 const f=fixture({width:3840,height:2160});await f.backend.apply(f.plan);expect(f.wait).toHaveBeenCalledOnce();expect(f.calls.some(c=>c[0]==='setwp')).toBe(true);expect(f.calls.some(c=>c[0]==='screenshot')).toBe(false)
})
it.each([undefined,{width:0,height:2160},{width:3840,height:0}])('rejects missing or zero-size decoded-frame receipts',async media=>{const f=fixture(media);await expect(f.backend.apply(f.plan)).rejects.toThrow('未返回已解码画面')})
it('rejects a receipt superseded by another player state',async()=>{const f=fixture({width:3840,height:2160},false);await expect(f.backend.apply(f.plan)).rejects.toThrow('未返回已解码画面')})

it('applies grouped volume exactly once and retains a single host gain across volume changes',async()=>{
 const backend=new LivelyBackend('unused','unused'),command=vi.fn(async(_args:string[])=>{}),settings=vi.fn(async()=>{})
 const port=backend as any;port.ensure=async()=>{};port.command=command;port.outfit={settings}
 await backend.settings(false,50);expect(command).toHaveBeenCalledWith(['app','--volume','100']);expect(settings).toHaveBeenLastCalledWith(false,50,true)
 await backend.settings(false,25);expect(command.mock.calls.filter(([args])=>args[1]==='--volume')).toHaveLength(1);expect(settings).toHaveBeenLastCalledWith(false,25,true)
 await backend.settings(false,0);expect(settings).toHaveBeenLastCalledWith(false,0,true)
 port.outfit=undefined;await backend.settings(false,30);expect(command).toHaveBeenCalledWith(['app','--volume','30'])
})
