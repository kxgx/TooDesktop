import {afterEach,expect,it,vi} from 'vitest'
import {mkdtempSync,rmSync,writeFileSync,readFileSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {randomUUID} from 'node:crypto'
import {Companion} from '../packages/core/companion.ts'
import {GameLauncher,steamGameUrl} from '../packages/core/game-launcher.ts'
import {companionCommand} from '../packages/contracts/companion.ts'
import {validateVoiceRecording} from '../packages/ai/voice.ts'
import type {LocalVoice} from '../packages/ai/voice.ts'
import type {AssistantUpdate} from '../packages/contracts/assistant.ts'
import {managedModel} from '../packages/contracts/models.ts'
const cleanup:(()=>void)[]=[];afterEach(()=>cleanup.splice(0).forEach(fn=>fn()))
function fixture(){const root=mkdtempSync(join(tmpdir(),'too-companion-'));cleanup.push(()=>rmSync(root,{recursive:true,force:true}));const session=randomUUID(),task=randomUUID(),speech=randomUUID(),voice={snapshot:()=>({phase:'ready',stage:'ready',referenceReady:true,completedBytes:0,totalBytes:0}),synthesize:vi.fn(async()=>({id:speech,url:'too-voice://speech/'+speech+'.wav'})),transcribe:vi.fn(async()=> '你好'),stop:vi.fn(),close:vi.fn(async()=>{}),install:vi.fn(),cancelInstall:vi.fn(),enroll:vi.fn()};let tasks:any[]=[]
 const engine={overview:()=>({ready:true,detail:'fixture',sessions:[],tasks,models:[managedModel]}),command:vi.fn(async(c:any)=>c.type==='assistant.create'?{id:session}:c.type==='assistant.open'?{sessionId:session,messages:[],steps:[],questions:[]}:undefined),clearHistory:vi.fn(async(_sessionId:string)=>{}),close:vi.fn(async()=>{})}
 const report=vi.fn(),companion=new Companion({root,voice:voice as unknown as LocalVoice,agent:()=>engine as any,changed:vi.fn(),report,installedGames:async()=>[],chooseReference:async()=>undefined})
 const update=(phase='completed',text='你好呀。')=>{tasks=[{id:task,sessionId:session,phase,stage:'fixture',createdAt:'',updatedAt:''}];return{sequence:1,overview:engine.overview(),view:{sessionId:session,messages:[{id:randomUUID(),role:'assistant',text,timestamp:1,taskId:task}],steps:[],questions:[]}} as AssistantUpdate}
 return{root,companion,voice,engine,session,task,speech,update,report}}
it('sends text through an isolated Pi session with frozen configured model and scoped operation tools',async()=>{const f=fixture();await f.companion.command({type:'send',requestId:randomUUID(),text:'帮我打开游戏'},'orb');const call=f.engine.command.mock.calls.find(([c])=>c.type==='assistant.submit')![0];expect(call.modelId).toBe('managed-qwen');expect(call.sessionId).toBe(f.session);expect(call.tools).toContain('game_launch');expect(call.tools).not.toContain('powershell');expect(call.tools).not.toContain('extension');expect(call.desktopReference).toBe(false)})
it('synthesizes only the completed reply once, validates playback owner/id and clears speech on cancel',async()=>{const f=fixture();await f.companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb');const update=f.update();f.companion.update(update);await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));f.companion.update(update);expect(f.voice.synthesize).toHaveBeenCalledTimes(1);await expect(f.companion.command({type:'playback',id:f.speech,state:'ended'},'main')).rejects.toThrow('已失效');await expect(f.companion.command({type:'playback',id:randomUUID(),state:'ended'},'orb')).rejects.toThrow('已失效');await f.companion.command({type:'cancel'},'orb');expect(f.companion.snapshot().speech).toBeUndefined();expect(f.voice.stop).toHaveBeenCalled()})
it('never reads an old completed answer aloud during restart',async()=>{const f=fixture();writeFileSync(join(f.root,'session.json'),JSON.stringify({id:f.session}));f.update();const restarted=new Companion({root:f.root,voice:f.voice as unknown as LocalVoice,agent:()=>f.engine as any,changed:vi.fn(),report:vi.fn(),installedGames:async()=>[],chooseReference:async()=>undefined});await restarted.initialize();restarted.update(f.update());await Promise.resolve();expect(f.voice.synthesize).not.toHaveBeenCalled()})
it('keeps text chat available without speech models and records real playback failure',async()=>{const f=fixture();f.voice.snapshot=()=>({phase:'missing',stage:'missing',referenceReady:true,completedBytes:0,totalBytes:0}) as any;await f.companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb');f.companion.update(f.update());expect(f.companion.snapshot().phase).toBe('idle');expect(f.voice.synthesize).not.toHaveBeenCalled();f.voice.snapshot=()=>({phase:'ready',stage:'ready',referenceReady:true,completedBytes:0,totalBytes:0});await f.companion.speak('你好','orb');await f.companion.command({type:'playback',id:f.speech,state:'failed'},'orb');expect(f.report).toHaveBeenCalled();expect(f.companion.snapshot().phase).toBe('failed')})
it('cancels a pending session creation before it can submit a new Pi task',async()=>{const f=fixture();let release!:(v:any)=>void;const created=new Promise(resolve=>release=resolve);f.engine.command.mockImplementation(async(c:any)=>c.type==='assistant.create'?await created as any:undefined);const sending=f.companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb');await f.companion.cancel();release({id:f.session});await expect(sending).rejects.toMatchObject({name:'AbortError'});expect(f.engine.command.mock.calls.some(([c])=>c.type==='assistant.submit')).toBe(false);expect(f.companion.snapshot().phase).toBe('idle')})
it('restricts settings/install/reference to main and rejects stale settings without changing saved configuration',async()=>{const f=fixture(),settings=f.companion.settings();for(const type of ['settings','install-voice','voice-reference','installed-games'] as const)await expect(f.companion.command({type},'orb')).rejects.toThrow('不允许');const next={...settings,speakReplies:false};await f.companion.command({type:'configure',settings:next},'main');await expect(f.companion.command({type:'configure',settings},'main')).rejects.toThrow('已变化');expect(f.companion.settings().speakReplies).toBe(false)})
it('launches only a configured numeric Steam ID without any shell or renderer URL',async()=>{const game={id:randomUUID(),name:'星露谷物语',aliases:['种田'],steamAppId:'413150'},open=vi.fn(async()=>{}),launcher=new GameLauncher(()=>[game],open);expect(launcher.list()).toEqual([{id:game.id,name:game.name,aliases:game.aliases}]);await launcher.launch(game.id);expect(open).toHaveBeenCalledWith('steam://rungameid/413150');await expect(launcher.launch(randomUUID())).rejects.toThrow('不在');expect(()=>steamGameUrl({...game,steamAppId:'413150/../../evil'})).toThrow('无效');expect(companionCommand.safeParse({type:'send',requestId:randomUUID(),text:'你好',command:'powershell'}).success).toBe(false)})
it('rejects malformed, oversized and disguised recording payloads before the speech runtime',()=>{const bytes=Buffer.alloc(44+3200);bytes.write('RIFF');bytes.writeUInt32LE(bytes.length-8,4);bytes.write('WAVEfmt ',8);bytes.writeUInt32LE(16,16);bytes.writeUInt16LE(1,20);bytes.writeUInt16LE(1,22);bytes.writeUInt32LE(16000,24);bytes.writeUInt32LE(32000,28);bytes.writeUInt16LE(2,32);bytes.writeUInt16LE(16,34);bytes.write('data',36);bytes.writeUInt32LE(bytes.length-44,40);expect(()=>validateVoiceRecording(bytes)).not.toThrow();const stereo=Buffer.from(bytes);stereo.writeUInt16LE(2,22);expect(()=>validateVoiceRecording(stereo)).toThrow();const corrupt=Buffer.from(bytes);corrupt.writeUInt32LE(999,40);expect(()=>validateVoiceRecording(corrupt)).toThrow();expect(()=>validateVoiceRecording(Buffer.alloc(3_000_000))).toThrow()})

it('waits for actual started then ended playback before an action can run, even with ordinary reply speech disabled',async()=>{
 const f=fixture(),settings=f.companion.settings();await f.companion.command({type:'configure',settings:{...settings,speakReplies:false}},'main')
 const execute=vi.fn(),waiting=f.companion.beforeAction('好，我来帮你打开游戏。',new AbortController().signal).then(execute)
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));expect(execute).not.toHaveBeenCalled()
 await f.companion.command({type:'playback',id:f.speech,state:'started'},'orb');expect(execute).not.toHaveBeenCalled()
 await f.companion.command({type:'playback',id:f.speech,state:'ended'},'orb');await waiting;expect(execute).toHaveBeenCalledOnce()
 await expect(f.companion.command({type:'playback',id:f.speech,state:'ended'},'orb')).rejects.toThrow('已失效');expect(execute).toHaveBeenCalledOnce()
})
it.each(['failed','cancelled','ended'] as const)('does not execute on %s playback without a successful start/end pair',async state=>{
 const f=fixture(),execute=vi.fn(),waiting=f.companion.beforeAction('好，我来帮你换桌面。',new AbortController().signal).then(execute);const failed=expect(waiting).rejects.toThrow('动作未执行')
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'))
 await f.companion.command({type:'playback',id:f.speech,state},'orb');await failed;expect(execute).not.toHaveBeenCalled()
})
it('drops pending actions on task cancellation and blocks actions when voice is missing',async()=>{
 const f=fixture(),execute=vi.fn(),controller=new AbortController(),waiting=f.companion.beforeAction('准备打开游戏。',controller.signal).then(execute);const failed=expect(waiting).rejects.toMatchObject({name:'AbortError'})
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));controller.abort();await failed;expect(execute).not.toHaveBeenCalled();expect(f.companion.snapshot().speech).toBeUndefined()
 f.voice.snapshot=()=>({phase:'missing',stage:'missing',referenceReady:false,completedBytes:0,totalBytes:0}) as any
 await expect(f.companion.beforeAction('打开游戏。',new AbortController().signal)).rejects.toThrow('准备图零零声音')
})

it('persists independent voice volume without overwriting other settings, and keeps changes main-only',async()=>{
 const f=fixture(),before=f.companion.settings();await expect(f.companion.command({type:'volume',volume:40},'orb')).rejects.toThrow('不允许')
 await f.companion.command({type:'volume',volume:40},'main');expect(f.companion.settings()).toEqual({...before,volume:40,revision:before.revision+1});expect(f.companion.snapshot().volume).toBe(40)
 const saved=JSON.parse(readFileSync(join(f.root,'settings.json'),'utf8'));expect(saved.volume).toBe(40)
 expect(companionCommand.safeParse({type:'volume',volume:101}).success).toBe(false);expect(companionCommand.safeParse({type:'volume',volume:-1}).success).toBe(false)
 await f.companion.command({type:'volume',volume:0},'main');await expect(f.companion.beforeAction('打开游戏。',new AbortController().signal)).rejects.toThrow('调高图零零播报音量')
})

it('speaks the action announcement first and leaves its final execution receipt as text without a second late utterance',async()=>{
 const f=fixture();await f.companion.command({type:'send',requestId:randomUUID(),text:'打开游戏'},'orb');f.companion.update(f.update('executing-tool',''))
 const waiting=f.companion.beforeAction('好，我来帮你打开游戏。',new AbortController().signal)
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));await f.companion.command({type:'playback',id:f.speech,state:'started'},'orb');await f.companion.command({type:'playback',id:f.speech,state:'ended'},'orb');await waiting
 f.companion.update(f.update('completed','已向 Steam 发送启动请求。'));await Promise.resolve();expect(f.voice.synthesize).toHaveBeenCalledOnce();expect(f.companion.snapshot().phase).toBe('idle')
})

it('clears only the main-owned companion session from the panel and preserves voice/game/model settings',async()=>{
 const f=fixture(),settings=f.companion.settings();await f.companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb');f.companion.update(f.update('executing-tool'))
 const cleared=await f.companion.command({type:'clear-history'},'orb');expect(cleared.ok).toBe(true);expect(f.engine.clearHistory).toHaveBeenCalledWith(f.session);expect(f.companion.snapshot()).toMatchObject({phase:'idle',messages:[],steps:[],questions:[]});expect(f.companion.settings()).toEqual(settings);expect(JSON.parse(readFileSync(join(f.root,'session.json'),'utf8'))).toEqual({})
 expect(companionCommand.safeParse({type:'clear-history',sessionId:randomUUID()}).success).toBe(false)
})

it('shows submitted text immediately while Pi initializes and reconciles its accepted user message once',async()=>{
 const f=fixture();let release!:(v:unknown)=>void;const creating=new Promise(resolve=>release=resolve)
 f.engine.command.mockImplementation(async(c:any)=>c.type==='assistant.create'?await creating as any:undefined)
 const sending=f.companion.command({type:'send',requestId:randomUUID(),text:'打开影之刃零'},'orb')
 expect(f.companion.snapshot().messages.map(m=>m.text)).toEqual(['打开影之刃零'])
 release({id:f.session});await sending
 const update=f.update('executing-tool','');update.view!.messages=[{id:'accepted-user',role:'user',text:'打开影之刃零',timestamp:Date.now(),taskId:f.task}];f.companion.update(update)
 expect(f.companion.snapshot().messages.filter(m=>m.role==='user')).toHaveLength(1);expect(f.companion.snapshot().messages[0].id).toBe('accepted-user')
})

it('publishes the utterance before synthesis, retains it across Pi updates, and executes only after the voice finishes',async()=>{
 const f=fixture();await f.companion.command({type:'send',requestId:randomUUID(),text:'打开游戏'},'orb')
 const update=f.update('executing-tool','');update.view!.messages=[{id:'user',role:'user',text:'打开游戏',timestamp:Date.now()-100,taskId:f.task}];f.companion.update(update)
 const announcement='好，我来帮你打开影之刃零。',execute=vi.fn()
 f.voice.synthesize.mockImplementation(async()=>{expect(f.companion.snapshot().messages.at(-1)?.text).toBe(announcement);return{id:f.speech,url:'too-voice://speech/'+f.speech+'.wav'}})
 const waiting=f.companion.beforeAction(announcement,new AbortController().signal).then(execute)
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));f.companion.update(update)
 expect(f.companion.snapshot().messages.map(m=>m.text)).toEqual(['打开游戏',announcement]);expect(execute).not.toHaveBeenCalled()
 await f.companion.command({type:'playback',id:f.speech,state:'started'},'orb');expect(execute).not.toHaveBeenCalled()
 await f.companion.command({type:'playback',id:f.speech,state:'ended'},'orb');await waiting;expect(execute).toHaveBeenCalledOnce()
 const completed=f.update('completed','请求已发送。');completed.view!.messages=[...update.view!.messages,{id:'receipt',role:'assistant',text:'请求已发送。',timestamp:Date.now()+1,taskId:f.task}];f.companion.update(completed)
 expect(f.companion.snapshot().messages.map(m=>m.text)).toEqual(['打开游戏',announcement,'请求已发送。']);expect(f.voice.synthesize).toHaveBeenCalledOnce()
})

it('restores announcement text without replaying its voice and removes it when this chat is cleared',async()=>{
 const f=fixture();await f.companion.command({type:'send',requestId:randomUUID(),text:'打开游戏'},'orb');f.companion.update(f.update('executing-tool',''))
 const controller=new AbortController(),waiting=f.companion.beforeAction('好，我来打开游戏。',controller.signal);const aborted=expect(waiting).rejects.toMatchObject({name:'AbortError'})
 await vi.waitFor(()=>expect(f.companion.snapshot().phase).toBe('speaking'));controller.abort();await aborted
 const file=join(f.root,'display',f.session+'.json');expect(JSON.parse(readFileSync(file,'utf8')).messages[0].text).toBe('好，我来打开游戏。')
 const restarted=new Companion({root:f.root,voice:f.voice as unknown as LocalVoice,agent:()=>f.engine as any,changed:vi.fn(),report:vi.fn(),installedGames:async()=>[],chooseReference:async()=>undefined});await restarted.initialize()
 expect(restarted.snapshot().messages.map(m=>m.text)).toEqual(['好，我来打开游戏。']);expect(f.voice.synthesize).toHaveBeenCalledOnce()
 await restarted.command({type:'clear-history'},'orb');expect(restarted.snapshot().messages).toEqual([])
 expect(()=>readFileSync(file,'utf8')).toThrow()
})
it('R027 (D011): each character has her own orb conversation; switching opens hers and deleting her forgets it',async()=>{
 const root=mkdtempSync(join(tmpdir(),'too-companion-'));cleanup.push(()=>rmSync(root,{recursive:true,force:true}))
 const voice={snapshot:()=>({phase:'ready',stage:'ready',referenceReady:true,completedBytes:0,totalBytes:0}),synthesize:vi.fn(),transcribe:vi.fn(),stop:vi.fn(),close:vi.fn(async()=>{}),install:vi.fn(),cancelInstall:vi.fn(),enroll:vi.fn()}
 const created:string[]=[],opened:string[]=[],cleared:string[]=[]
 const engine={overview:()=>({ready:true,detail:'fixture',sessions:[],tasks:[],models:[managedModel]}),command:vi.fn(async(c:any)=>{if(c.type==='assistant.create'){const id=randomUUID();created.push(id);return{id}}if(c.type==='assistant.open'){opened.push(c.sessionId);return{sessionId:c.sessionId,messages:[],steps:[],questions:[]}}return undefined}),clearHistory:vi.fn(async(id:string)=>{cleared.push(id)}),close:vi.fn(async()=>{})}
 let who='tuling'
 const companion=new Companion({root,voice:voice as unknown as LocalVoice,agent:()=>engine as any,changed:vi.fn(),report:vi.fn(),installedGames:async()=>[],chooseReference:async()=>undefined,character:()=>who})
 await companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb')
 const tulingSession=created[0];expect(JSON.parse(readFileSync(join(root,'session.json'),'utf8')).id).toBe(tulingSession)
 who='char-'+randomUUID();await companion.characterChanged()
 await companion.command({type:'send',requestId:randomUUID(),text:'你好'},'orb')
 const hers=created[1];expect(hers).not.toBe(tulingSession)
 expect(JSON.parse(readFileSync(join(root,`session-${who}.json`),'utf8')).id).toBe(hers)
 expect(JSON.parse(readFileSync(join(root,'session.json'),'utf8')).id).toBe(tulingSession)   // 图零零's stays hers
 const xue=who;who='tuling';await companion.characterChanged();expect(opened.at(-1)).toBe(tulingSession)
 await companion.forgetCharacter(xue);expect(cleared).toEqual([hers])
})
it('R027 ↔ R040: a finished orb reply is handed over once, with the active character and what the user asked',async()=>{
 const f=fixture(),exchanges:string[][]=[]
 const c=new (f.companion.constructor as typeof Companion)({root:f.root,voice:f.voice as unknown as LocalVoice,agent:()=>f.engine as any,changed:vi.fn(),report:vi.fn(),installedGames:async()=>[],chooseReference:async()=>undefined,character:()=>'tuling',onExchange:(who,user,reply)=>exchanges.push([who,user,reply])})
 await c.command({type:'send',requestId:randomUUID(),text:'帮我打开游戏'},'orb')
 const u=f.update();u.view!.messages.unshift({id:randomUUID(),role:'user',text:'帮我打开游戏',timestamp:0} as any)
 c.update(u);c.update(u)
 expect(exchanges).toEqual([['tuling','帮我打开游戏','你好呀。']])
})
