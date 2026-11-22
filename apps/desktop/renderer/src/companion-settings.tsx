import {useEffect,useState} from 'react'
import type {CompanionCommand,CompanionSettings as Config} from '../../../../packages/contracts/companion.ts'
import type {ModelProfile} from '../../../../packages/contracts/models.ts'
import type {Command,Snapshot} from '../../../../packages/contracts/index.ts'
import {useCompanion} from './companion-audio.ts'
import {Select} from './ui/select.tsx'
import './companion.css'
function VolumeSlider({label,value,disabled,onCommit}:{label:string;value:number;disabled?:boolean;onCommit(value:number):void}){
 const [draft,setDraft]=useState(value);useEffect(()=>setDraft(value),[value])
 return <label className="companion-setting-row companion-volume"><span>{label}<small>0 为静音 · 松开后自动保存</small></span><input aria-label={label} type="range" min={0} max={100} value={draft} disabled={disabled} onChange={e=>setDraft(Number(e.target.value))} onPointerUp={e=>onCommit(Number(e.currentTarget.value))} onPointerCancel={()=>setDraft(value)} onKeyUp={e=>{if(['ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Home','End'].includes(e.key))onCommit(Number(e.currentTarget.value))}}/><output>{draft}%</output></label>
}
export function CompanionSettings({snapshot,request}:{snapshot:Snapshot;request(command:Command):Promise<unknown>}){
 const voice=useCompanion('main'),[config,setConfig]=useState<Config>(),[,setModels]=useState<ModelProfile[]>([]),[games,setGames]=useState<{name:string;steamAppId:string}[]>([]),[name,setName]=useState(''),[appId,setAppId]=useState(''),[aliases,setAliases]=useState(''),[error,setError]=useState(''),[pending,setPending]=useState(false)
 async function run(command:CompanionCommand){setPending(true);setError('');try{const r=await window.too.companion(command);if(!r.ok){setError(r.error);return}voice.setState(r.state);if(r.settings){const saved=r.settings;setConfig(current=>command.type==='volume'&&current?{...current,volume:saved.volume,revision:saved.revision}:saved)}if(r.models)setModels(r.models);if(r.games)setGames(r.games);return r}catch{setError('图零零设置暂时无法读取，请重试或复制诊断')}finally{setPending(false)}}
 useEffect(()=>{void run({type:'settings'})},[])
 /** Saved at once, like every other settings page (inputs wait while a save is on its way). */
 function change(patch:Partial<Config>){if(config){setConfig({...config,...patch});void run({type:'configure',settings:{...config,...patch}})}}
 function add(){if(!config)return;if(!name.trim()||!/^[1-9]\d{0,9}$/.test(appId)){setError('请填写游戏名称和有效的 Steam 游戏 ID');return}if(config.games.some(g=>g.steamAppId===appId)){setError('这个游戏已经在名单里了');return}change({games:[...config.games,{id:crypto.randomUUID(),name:name.trim(),steamAppId:appId,aliases:[...new Set(aliases.split(/[,，、\n]/).map(a=>a.trim()).filter(Boolean))]}]});setName('');setAppId('');setAliases('')}
 const status=voice.state?.voice
 const widget=snapshot.desktop.interactionWidget.enabled
 return <section className="companion-settings" aria-label="悬浮球设置"><h3>显示</h3>
  <label className="companion-setting-row"><div><strong>显示桌面悬浮球</strong><p>拖动可调整位置，点击打开对话与互动。</p></div><input type="checkbox" aria-label="显示桌面悬浮球" checked={widget} disabled={pending} onChange={e=>{const enabled=e.target.checked;setPending(true);void request({type:'desktop.interaction.widget',patch:{enabled}}).catch(()=>setError('悬浮球设置未保存，请重试')).finally(()=>setPending(false))}}/></label>
  <h3>对话与声音</h3>{!config?<p className="companion-settings-note">正在读取设置…</p>:<>
  <VolumeSlider label="TA 说话的音量" value={config.volume} disabled={pending} onCommit={volume=>void run({type:'volume',volume})}/>
  <label className="companion-setting-row"><span>回复时读出来</span><input type="checkbox" checked={config.speakReplies} disabled={pending} onChange={e=>change({speakReplies:e.target.checked})}/></label>
  <label className="companion-setting-row"><span>允许按我的指令更换桌面</span><input type="checkbox" checked={config.desktopActions} disabled={pending} onChange={e=>change({desktopActions:e.target.checked})}/></label>
  <div className="companion-setting-row"><div><strong>语音</strong><p>{status?.stage||'正在检查语音环境'}{status?.totalBytes?` · ${(status.completedBytes/1048576).toFixed(0)} / ${(status.totalBytes/1048576).toFixed(0)} MB`:''}</p></div><span>{status?.phase==='ready'?'已就绪':status?.phase==='installing'?'准备中':'待准备'}</span></div>
  <p className="companion-settings-note">运行方式选「本地」时才用：语音识别与合成在本机运行，首次使用需下载约 3 GB 模型。</p>
  <div className="companion-settings-actions">{status?.phase==='installing'?<button disabled={pending} onClick={()=>void run({type:'cancel-install'})}>暂停下载</button>:status?.phase!=='ready'?<button disabled={pending} onClick={()=>void run({type:'install-voice'})}>安装本地语音</button>:<><button disabled={pending} onClick={()=>{voice.unlock();void run({type:'preview-voice'})}}>试听 TA 的声音</button><button disabled={pending} onClick={()=>void run({type:'voice-reference'})}>换一段参考录音</button></>}<button disabled={pending} onClick={()=>void run({type:'cancel'})}>停止说话 / 对话</button></div>
  <h3>打开游戏</h3><p className="companion-settings-note">配置后可以对 TA 说“打开游戏名”，也可以使用下面的别名。只启动名单里的游戏。</p>
  <div className="companion-settings-actions"><button disabled={pending} onClick={()=>void run({type:'installed-games'})}>读取本机 Steam 游戏</button>{games.length>0&&<Select aria-label="选择已安装的 Steam 游戏" value="" onChange={e=>{const game=games.find(g=>g.steamAppId===e.target.value);if(game){setName(game.name);setAppId(game.steamAppId)}}}><option value="" disabled>选择一个已安装游戏</option>{games.map(g=><option key={g.steamAppId} value={g.steamAppId}>{g.name}</option>)}</Select>}</div>
  <div className="companion-game-form"><label>游戏名称<input aria-label="游戏名称" maxLength={60} value={name} onChange={e=>setName(e.target.value)} placeholder="例如：星露谷物语"/></label><label>Steam 游戏 ID<input aria-label="Steam 游戏 ID" maxLength={10} inputMode="numeric" value={appId} onChange={e=>setAppId(e.target.value.replace(/\D/g,''))} placeholder="例如：413150"/></label><label>口头别名，用逗号分隔<input aria-label="游戏口头别名" value={aliases} onChange={e=>setAliases(e.target.value)} placeholder="例如：星露谷，种田游戏"/></label></div><div className="companion-settings-actions"><button disabled={pending||config.games.length>=60} onClick={add}>加入游戏名单</button></div>
  <ul className="companion-game-list">{config.games.map(g=><li key={g.id}><div>{g.name}<small>Steam {g.steamAppId}{g.aliases.length?' · '+g.aliases.join('、'):''}</small></div><button aria-label={'移除'+g.name} disabled={pending} onClick={()=>change({games:config.games.filter(item=>item.id!==g.id)})}>移除</button></li>)}</ul>
  <div className="companion-settings-actions"><button disabled={pending} onClick={()=>void run({type:'new-conversation'})}>悬浮球开始新对话</button></div>
 </>}{(error||status?.error||voice.error)&&<div className="companion-error" role="alert">{error||status?.error||voice.error}<button onClick={()=>void window.too.request({type:'app.copy-diagnostics'})}>复制诊断</button><button onClick={()=>void run({type:'settings'})}>重新读取</button></div>}</section>
}
