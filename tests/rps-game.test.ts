import {afterEach,expect,it,vi} from 'vitest'
import {randomUUID} from 'node:crypto'
import {existsSync,mkdtempSync,readFileSync,writeFileSync,rmSync,copyFileSync,mkdirSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join,resolve} from 'node:path'
import {loadRpsCatalog,RpsGame,rpsClip,rpsOutcome} from '../packages/core/rps-game.ts'
import {rpsControlsBounds,rpsControlsShape} from '../packages/core/rps-layout.ts'
import {rpsJoin,rpsMinimumPlayMs,rpsSubtitleAt} from '../packages/core/rps-playback.ts'
import {commandSchema,type DesktopState,type RpsMove} from '../packages/contracts/index.ts'
import {rpsSurfaceRequests} from '../packages/contracts/rps.ts'
import {rpsMediaHandler} from '../apps/desktop/main/rps-media.ts'
import type {EventCoordinator} from '../packages/events/coordinator.ts'
import type {DesktopPlayback} from '../packages/core/desktop-playback.ts'
const clean:(()=>Promise<void>|void)[]=[]
afterEach(async()=>{for(const f of clean.splice(0).reverse())await f()})
const moves:RpsMove[]=['rock','scissors','paper']
// The game's videos are not part of the open-source repository; tests that read them skip without them.
const hasMedia=existsSync(resolve('resources/rps-game/academy-v1/idle.mp4'))
const catalog=hasMedia?loadRpsCatalog(resolve('resources/rps-game')):[]
it.skipIf(!hasMedia)('shows only the spoken cue at the decoded media time, clearing gaps, replay and idle without fabricated dialogue',()=>{
 const a=catalog.find(a=>a.outfitId==='rabbit-v1'&&a.name==='rock-lose')!
 expect(rpsSubtitleAt(a.subtitles,500)).toBe('剪刀、石头、布！');expect(rpsSubtitleAt(a.subtitles,1500)).toBe('')
 expect(rpsSubtitleAt(a.subtitles,2500)).toBe('我输了。');expect(rpsSubtitleAt(a.subtitles,4600)).toBe('不过我下次一定要赢回来！')
 expect(rpsSubtitleAt(a.subtitles,7000)).toBe('');expect(rpsSubtitleAt(a.subtitles,NaN)).toBe('');expect(rpsSubtitleAt(a.subtitles,-1)).toBe('')
 expect(catalog.filter(a=>a.name==='idle').every(a=>a.subtitles.length===0)).toBe(true)
 for(const m of catalog)for(const cue of m.subtitles){expect(rpsSubtitleAt(m.subtitles,cue.startMs)).toBe(cue.text);expect(rpsSubtitleAt(m.subtitles,cue.endMs)).not.toBe(cue.text)}
})
it.skipIf(!hasMedia)('keeps controls out of the central throw area on landscape screens and above the face in portrait',()=>{
 for(const a of [{x:0,y:0,width:2560,height:1400},{x:0,y:0,width:1060,height:680},{x:-1920,y:0,width:1920,height:1040}]){
  const b=rpsControlsBounds(a);expect(b.x+b.width).toBeLessThan(a.x+a.width*.25);expect(b.height).toBe(336)
 }
 const a={x:-1440,y:-1000,width:1440,height:2520},b=rpsControlsBounds(a);expect(b.y+b.height).toBeLessThan(a.y+a.height*.12);expect(b.width).toBe(620)
})
it.skipIf(!hasMedia)('judges all nine pairs fairly and chooses videos from the character perspective',()=>{
 const expected=[['tie','win','lose'],['lose','tie','win'],['win','lose','tie']]
 for(let p=0;p<3;p++)for(let o=0;o<3;o++){const result=expected[p][o];expect(rpsOutcome(moves[p],moves[o])).toBe(result);expect(rpsClip(moves[p],moves[o])).toBe(`${moves[o]}-${result==='tie'?'tie':result==='win'?'lose':'win'}`)}
})
function fixture(ready=()=>true,media=catalog){
 let clock=0
 const assets=catalog.filter(a=>a.outfitId==='rabbit-v1')
 const release=vi.fn(),settings=vi.fn(async()=>{}),random=vi.fn(()=> 'scissors' as RpsMove)
 const desktopState={activeMode:'tuling',outfitAssignments:[{item:{kind:'asset',id:assets[0].id},outfitId:'rabbit-v1'}],profiles:{tuling:{current:{kind:'asset',id:assets[0].id},settings:{paused:false,volume:42,wallpaperDisplayId:'second'}}}} as unknown as DesktopState
 const desktop={snapshot:()=>structuredClone(desktopState),holdAmbient:vi.fn(()=>release),busy:false} as unknown as DesktopPlayback
 const events={busy:false,state:{phase:'idle' as string,kind:undefined as string|undefined},rpsState:vi.fn(),trigger:vi.fn(async()=>{events.busy=true;events.state={phase:'running',kind:'rps'}}),cancel:vi.fn(async()=>{events.busy=false;events.state={phase:'idle',kind:undefined}})}
 const game=new RpsGame({media,desktop,events:events as unknown as EventCoordinator,displays:()=>[{id:'second',index:2,name:'竖屏',primary:false,bounds:{x:-1440,y:-900,width:1440,height:2560},scaleFactor:1}],settings,changed:vi.fn(),report:vi.fn(),ready,now:()=>clock,random})
 clean.push(()=>game.close());return{game,events,settings,random,desktop,desktopState,release,advance:(ms:number)=>{clock+=ms}}
}
it.skipIf(!hasMedia)('commits a hidden opponent before choice, scores once, rejects duplicate/stale choices and preserves desktop data',async()=>{
 const f=fixture(),before=structuredClone(f.desktopState);await f.game.start();const s=f.game.snapshot();expect(f.random).toHaveBeenCalledTimes(1);expect(s.opponent).toBeUndefined();expect(s.outcome).toBeUndefined();expect(f.settings).toHaveBeenCalledWith(true,0)
 expect(f.events.trigger).toHaveBeenCalledWith(expect.any(Object),expect.any(Object),false,expect.any(Array),expect.objectContaining({game:expect.objectContaining({displayId:'second',media:expect.any(Array)})}))
 f.game.choose(s.sessionId!,s.roundId!,'rock');expect(f.game.snapshot().clip).toBe('scissors-lose');expect(f.game.snapshot().opponent).toBeUndefined();expect(f.random).toHaveBeenCalledTimes(1)
 expect(()=>f.game.choose(s.sessionId!,s.roundId!,'paper')).toThrow('已经出拳');expect(()=>f.game.complete(s.sessionId!,s.roundId!)).toThrow('请等')
 f.advance(8000);f.game.complete(s.sessionId!,s.roundId!);f.game.complete(s.sessionId!,s.roundId!);expect(f.game.snapshot().score).toEqual({player:1,tuling:0,ties:0});expect(f.game.snapshot().opponent).toBe('scissors')
 f.game.again(s.sessionId!,s.roundId!);expect(f.random).toHaveBeenCalledTimes(2);expect(()=>f.game.choose(s.sessionId!,s.roundId!,'rock')).toThrow('已经结束')
 await f.game.stop(s.sessionId!);expect(f.settings).toHaveBeenLastCalledWith(false,42);expect(f.release).toHaveBeenCalledTimes(1);expect(f.desktop.snapshot()).toEqual(before)
})
it.skipIf(!hasMedia)('uses the outfit-specific tie video, counts a draw without awarding either player and can play another round',async()=>{
 const f=fixture();await f.game.start();const s=f.game.snapshot();f.game.choose(s.sessionId!,s.roundId!,'scissors');expect(f.game.snapshot().clip).toBe('scissors-tie');expect(()=>f.game.complete(s.sessionId!,s.roundId!)).toThrow('请等');f.advance(8000);f.game.complete(s.sessionId!,s.roundId!);expect(f.game.snapshot()).toMatchObject({phase:'result',outcome:'tie',score:{player:0,tuling:0,ties:1}});f.game.again(s.sessionId!,s.roundId!);expect(f.game.snapshot()).toMatchObject({phase:'choosing',round:2})
})
it.skipIf(!hasMedia)('binds all fourteen complete sets to the applied outfit, keeps browsing independent, and refuses missing sets',async()=>{
 for(const outfitId of new Set(catalog.map(a=>a.outfitId))){
  const f=fixture();f.desktopState.outfitAssignments[0].outfitId=outfitId
  await f.game.start();expect(f.game.snapshot()).toMatchObject({outfitId,phase:'choosing'})
  const presentation=f.events.trigger.mock.calls[0] as unknown as [unknown,unknown,unknown,unknown,{game:{media:typeof catalog}}]
  expect(presentation[4].game.media).toHaveLength(10);expect(presentation[4].game.media.every(a=>a.outfitId===outfitId&&a.url.includes('/'+outfitId+'/'))).toBe(true)
  await f.game.stop()
 }
 const f=fixture();f.desktopState.outfitAssignments[0].outfitId='sport-v1';await expect(f.game.start()).rejects.toThrow('请先将');expect(f.settings).not.toHaveBeenCalled()
 const missing=fixture(()=>true,catalog.filter(a=>a.outfitId!=='rabbit-v1'||a.name!=='paper-tie'));await expect(missing.game.start()).rejects.toThrow('这套装扮');expect(missing.settings).not.toHaveBeenCalled();expect(missing.desktop.holdAmbient).not.toHaveBeenCalled()
})
it.skipIf(!hasMedia)('keeps each new throw/reaction complete with per-outfit return points and rejects early trimmed completion',async()=>{
 const assets=catalog.filter(a=>a.outfitId==='rabbit-v1')
 for(const asset of assets.filter(a=>a.name!=='idle')){const clip=asset.name as Parameters<typeof rpsJoin>[0],join=rpsJoin(clip,assets);expect(join.entryMs).toBe(0);expect(join.idleMs).toBeGreaterThanOrEqual(0);expect(join.idleMs).toBeLessThan(assets.find(a=>a.name==='idle')!.durationMs!);expect(rpsMinimumPlayMs(clip,assets)).toBe(asset.durationMs!-300)}
 const f=fixture();await f.game.start();const s=f.game.snapshot();f.game.choose(s.sessionId!,s.roundId!,'rock');const duration=assets.find(a=>a.name==='scissors-lose')!.durationMs!,minimum=rpsMinimumPlayMs('scissors-lose',assets)
 f.advance(minimum-1);expect(()=>f.game.complete(s.sessionId!,s.roundId!)).toThrow('请等');f.advance(1);f.game.complete(s.sessionId!,s.roundId!);expect(f.game.snapshot()).toMatchObject({phase:'result',score:{player:1,tuling:0,ties:0}})
})
it('clips the native panel corners but retains the complete centre and merges horizontal spans',()=>{
 const contains=(shape:ReturnType<typeof rpsControlsShape>,x:number,y:number)=>shape.some(r=>x>=r.x&&x<r.x+r.width&&y>=r.y&&y<r.y+r.height)
 for(const [width,height] of [[680,208],[480,208],[60,40]]){
  const shape=rpsControlsShape(width,height)
  for(const [x,y] of [[0,0],[width-1,0],[0,height-1],[width-1,height-1]])expect(contains(shape,x,y)).toBe(false)
  for(const [x,y] of [[width/2,0],[width/2,height-1],[0,height/2],[width-1,height/2],[width/2,height/2]])expect(contains(shape,x,y)).toBe(true)
  expect(shape.every(r=>r.x>=0&&r.y>=0&&r.x+r.width<=width&&r.y+r.height<=height&&r.width>0)).toBe(true)
  expect(shape.length).toBeLessThan(height);expect(shape.reduce((n,r)=>n+r.height,0)).toBe(height)
 }
})
it.skipIf(!hasMedia)('rejects competing sessions, restores failed preparation and releases the daily clock',async()=>{
 const f=fixture();f.events.busy=true;await expect(f.game.start()).rejects.toThrow('请先结束');expect(f.settings).not.toHaveBeenCalled();f.events.busy=false;f.events.trigger.mockRejectedValueOnce(Error('decode failed'));await expect(f.game.start()).rejects.toThrow('decode failed');expect(f.game.snapshot().phase).toBe('failed');expect(f.settings).toHaveBeenLastCalledWith(false,42);expect(f.release).toHaveBeenCalledTimes(1)
})
it.skipIf(!hasMedia)('waits for the original desktop to finish cold restore before offering a game',async()=>{const f=fixture(()=>false);expect(f.game.snapshot().available).toBe(false);await expect(f.game.start()).rejects.toThrow('桌面正在准备');expect(f.settings).not.toHaveBeenCalled();expect(f.events.trigger).not.toHaveBeenCalled()})
it.skipIf(!hasMedia)('cancels during backend preparation without creating an overlay or restoring a stale round',async()=>{
 const f=fixture();let release!:()=>void;f.settings.mockImplementationOnce(()=>new Promise<void>(r=>{release=r}));const start=f.game.start();const id=f.game.snapshot().sessionId!;const stop=f.game.stop(id);release();await Promise.all([start,stop]);expect(f.events.trigger).not.toHaveBeenCalled();expect(f.game.snapshot().phase).toBe('idle');expect(f.release).toHaveBeenCalledTimes(1)
})
it.skipIf(!hasMedia)('retains a failed restore for an explicit retry and prevents a new game from overtaking it',async()=>{
 const f=fixture();await f.game.start();f.settings.mockRejectedValueOnce(Error('backend unavailable'));await expect(f.game.stop()).rejects.toThrow('backend unavailable');expect(f.game.snapshot().phase).toBe('failed');expect(f.game.active).toBe(true);expect(f.release).not.toHaveBeenCalled();await expect(f.game.start()).rejects.toThrow('请先结束');await f.game.stop();expect(f.game.active).toBe(false);expect(f.release).toHaveBeenCalledTimes(1)
})
it.skipIf(!hasMedia)('validates original outfit bytes and rejects tampered paths before reading them',()=>{
 const assets=catalog.filter(a=>a.outfitId==='rabbit-v1');expect(assets).toHaveLength(10);expect(assets.every(a=>a.url.startsWith('too-rps://media/'))).toBe(true)
 const root=mkdtempSync(join(tmpdir(),'too-rps-'));clean.push(()=>rmSync(root,{recursive:true,force:true}));const c=JSON.parse(readFileSync('resources/rps-game/catalog.json','utf8'));c.media[0].file='../outside.mp4';writeFileSync(join(root,'catalog.json'),JSON.stringify(c));expect(()=>loadRpsCatalog(root)).toThrow('路径无效');c.media[0].file=c.media[0].outfitId+'/idle.mp4';writeFileSync(join(root,'catalog.json'),JSON.stringify(c));mkdirSync(join(root,c.media[0].outfitId));copyFileSync(join('resources/rps-game',c.media[0].file),join(root,c.media[0].file));writeFileSync(join(root,c.media[0].file),'wrong bytes');expect(()=>loadRpsCatalog(root)).toThrow('校验失败')
})
it('restricts floating game requests and rejects paths, invalid moves and missing round identities',()=>{
 for(const type of ['rps.choose','rps.complete','rps.again','rps.stop'])expect(rpsSurfaceRequests.has(type)).toBe(true)
 for(const type of ['rps.start','snapshot','assets.import','assistant.submit','event.trigger','music.start'])expect(rpsSurfaceRequests.has(type)).toBe(false)
 const sessionId=randomUUID(),roundId=randomUUID();expect(commandSchema.safeParse({type:'rps.choose',sessionId,roundId,move:'rock'}).success).toBe(true);for(const data of [{move:'gun'},{path:'C:/any'},{roundId:undefined}])expect(commandSchema.safeParse({type:'rps.choose',sessionId,roundId,move:'rock',...data}).success).toBe(false)
})
it.skipIf(!hasMedia)('serves only fixed outfit videos including ties, supports byte ranges, and denies invalid range/path/method requests',async()=>{
 const handler=rpsMediaHandler(resolve('resources/rps-game'));const full=readFileSync('resources/rps-game/shirt-v1/rock-win.mp4');const part=await handler(new Request('too-rps://media/shirt-v1/rock-win.mp4',{headers:{range:'bytes=16-95'}}));expect(part.status).toBe(206);expect(Buffer.from(await part.arrayBuffer())).toEqual(full.subarray(16,96));expect((await handler(new Request('too-rps://media/shirt-v1/rock-tie.mp4',{method:'HEAD'}))).headers.get('content-type')).toBe('video/mp4');for(const url of ['too-rps://media/catalog.json','too-rps://media/tie.svg','too-rps://media/idle.mp4','too-rps://media/unknown-v1/idle.mp4','too-rps://media/shirt-v1/idle.mp4/extra','too-rps://media/shirt-v1/%2e%2e%2fidle.mp4','too-rps://any/idle.mp4','too-rps://media/%2e%2e%2fprivate'])expect((await handler(new Request(url))).status).toBe(404);expect((await handler(new Request('too-rps://media/shirt-v1/idle.mp4',{headers:{range:'bytes=99999999999-'}}))).status).toBe(416)
})
it('keeps controls inside negative-coordinate, portrait and high-DPI work areas',()=>{
 for(const scale of [1,1.5,2,3])for(const a of [{x:0,y:0,width:1920,height:1040},{x:-1440,y:-1000,width:1440,height:2520},{x:0,y:0,width:1060,height:680}]){const b=rpsControlsBounds(a,scale);expect(b.x).toBeGreaterThanOrEqual(a.x);expect(b.y).toBeGreaterThanOrEqual(a.y);expect(b.x+b.width).toBeLessThanOrEqual(a.x+a.width);expect(b.y+b.height).toBeLessThanOrEqual(a.y+a.height);expect(b.width*scale).toBeLessThanOrEqual(2048)}
})
