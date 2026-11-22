import { useEffect, useState } from 'react'
import { Cloud, Cpu, Pencil, Plus, RotateCcw, Sparkles, Trash2, Wand2, X } from 'lucide-react'
import { onlineServices, tulingPermissions, tulingPersonas, type TulingModel, type TulingSettings as Settings, type TulingState } from '../../../../packages/contracts/tuling.ts'
import type { Asset } from '../../../../packages/contracts/index.ts'
import { Select } from './ui/select.tsx'
import { AssetPicker } from './asset-picker.tsx'
import { newer } from './tuling-chat.tsx'
import { TeachActionDialog } from './teach-action.tsx'
import { FullPermissionDialog } from './tuling-permission.tsx'
import { OnlineSpeechSettings } from './tuling-voice-settings.tsx'
import { AudioDevices, OnlineQuickSetup, WayChoice, currentWay, wayPatch, type Way } from './tuling-setup.tsx'
import { MemoryPanel } from './tuling-memory.tsx'
import { AiAssist } from './ai-assist.tsx'
import { ModelSummary } from './model-guide.tsx'
import { personaText } from '../../../../packages/core/tuling-persona.ts'

/**
 * The chat settings, one settings page per part: way (运行方式: 本地 / 在线, 操作权限), voice (语音与设备) and persona
 * (角色与记忆). Saved as soon as something changes.
 */
export function TulingSettings({ part, assets, onModels }: { part: 'way' | 'voice' | 'persona'; assets: Asset[]; onModels?(): void }) {
  const [picking, setPicking] = useState(false), [teach, setTeach] = useState<Asset>(), [askFull, setAskFull] = useState(false)
  const [state, setState] = useState<TulingState>()
  const [models, setModels] = useState<TulingModel[]>([])
  const [local, setLocal] = useState<{ ready: boolean; missing?: string }>()
  const [notice, setNotice] = useState('')
  const [adding, setAdding] = useState(false)
  const [word, setWord] = useState('')
  const [custom, setCustom] = useState('')
  const [way, setWay] = useState<Way>()
  async function refresh() { const r = await window.too.tuling({ type: 'models' }); if (r.ok) { setState(newer(r.state)); setModels(r.models || []); setLocal(r.local); setCustom(r.state.settings.customPersona) } }
  useEffect(() => { void refresh(); return window.too.subscribe(e => { if (e.type === 'tuling') setState(newer(e.state)) }) }, [])
  if (!state) return <p className="settings-note">正在读取设置…</p>
  const s = state.settings
  /** Show the change at once (a click must feel instant), then keep what the app saved, or go back on error. */
  async function save(patch: Partial<Settings>) {
    setNotice('')
    const before = state!
    setState({ ...before, settings: { ...before.settings, ...patch } })
    const r = await window.too.tuling({ type: 'configure', settings: { ...s, ...patch } })
    if (r.ok) setState(newer(r.state)); else { setState(before); setNotice(r.error) }
  }
  function addWord() {
    const value = word.trim()
    if (!/^\p{Script=Han}{2,8}$/u.test(value)) { setNotice('唤醒词要 2 到 8 个汉字'); return }
    if (s.wakeWords.includes(value) || s.wakeWords.length >= 8) return
    setWord(''); void save({ wakeWords: [...s.wakeWords, value], wakeCustom: true })
  }
  const allOnline = currentWay(s) === 'online'
  const shown = way ?? currentWay(s)
  /** One way for everything at once: chat, recognition and her voice (自定义在线 once set up). */
  async function choose(next: Way, current = state!) {
    // What the user picks leads straight to what it needs.
    if (next === 'local' && local && !local.ready) { onModels?.(); return }
    setWay(next)
    const patch = wayPatch(next, current.settings, current.voiceKeys, models)
    if (patch) { const r = await window.too.tuling({ type: 'configure', settings: { ...current.settings, ...patch } }); if (r.ok) setState(newer(r.state)); else setNotice(r.error) }
  }
  const runWay = <>
    <section>
      <h3 className="tuling-way-title">运行方式<button className="text-button" onClick={() => void save({ setupDone: false })}><RotateCcw size={13}/>重新运行配置向导</button></h3>
      <WayChoice value={shown} onChange={next => void choose(next)}/>
      <div className="tuling-way-body">{shown === 'local'
        ? <ModelSummary onManage={() => onModels?.()}/>
        : <><OnlineQuickSetup settings={s} models={models} onDone={next => { setState(newer(next)); void refresh() }}/>{allOnline && <p className="settings-note">对话、语音识别与语音合成均使用在线服务。</p>}</>}</div>
      {<details className="settings-more tuling-advanced"><summary>高级：分别设置对话、语音识别与语音合成</summary>
        <h4>对话</h4>
        <div className="settings-choices two">
          <button className={s.mode === 'local' ? 'selected' : ''} aria-pressed={s.mode === 'local'} onClick={() => void save({ mode: 'local' })}>
            <Cpu size={20}/><strong>本地</strong><small>{local?.ready ? '在本机运行，不联网，无使用费用' : '需先放置本地对话模型'}</small>
          </button>
          <button className={s.mode === 'online' ? 'selected' : ''} aria-pressed={s.mode === 'online'} disabled={!models.length} onClick={() => void save({ mode: 'online', modelId: models.some(m => m.id === s.modelId) ? s.modelId : models[0].id })}>
            <Cloud size={20}/><strong>在线</strong><small>{models.length ? '使用已添加的在线模型' : '需先在下方添加在线模型'}</small>
          </button>
        </div>
        {s.mode === 'online' && models.length > 0 && <label className="settings-row">使用的在线模型<Select aria-label="在线模型" value={s.modelId} onChange={e => void save({ modelId: e.target.value })}>{models.map(m => <option key={m.id} value={m.id}>{m.name} · {m.model}</option>)}</Select></label>}
        <div className="tuling-online-list">
          {models.map(m => <div key={m.id} className="tuling-online-item"><div><strong>{m.name}</strong><small>{m.model} · {m.hasKey ? '已保存 Key' : '未填写 Key'}</small></div>
            <button className="text-button" onClick={() => void window.too.tuling({ type: 'online-test', id: m.id }).then(r => setNotice(r.ok ? r.detail || '' : r.error))}>测试</button>
            <button className="icon-button" aria-label={'删除 ' + m.name} onClick={() => void window.too.tuling({ type: 'online-remove', id: m.id }).then(refresh)}><Trash2 size={15}/></button></div>)}
          {adding ? <OnlineForm onDone={async message => { setAdding(false); if (message) setNotice(message); await refresh() }}/> : <button onClick={() => setAdding(true)}><Plus size={15}/>添加在线模型</button>}
        </div>
        <OnlineSpeechSettings which="asr" value={s.asr} hasKey={state.voiceKeys?.asr ?? false} onSave={asr => save({ asr })} onNotice={setNotice}/>
        <OnlineSpeechSettings which="tts" value={s.tts} hasKey={state.voiceKeys?.tts ?? false} onSave={tts => save({ tts })} onNotice={setNotice}/>
      </details>}
    </section>
    <section>
      <h3>TA 能做多少事</h3>
      <p className="settings-note">让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。</p>
      <div className="tuling-personas">{tulingPermissions.map(p => <button key={p.id} className={s.permission === p.id ? 'selected' : ''} aria-pressed={s.permission === p.id} disabled={s.mode === 'local' && p.id !== 'chat'} onClick={() => p.id === 'full' && s.permission !== 'full' ? setAskFull(true) : void save({ permission: p.id })}><strong>{p.name}</strong><small>{p.hint}</small></button>)}</div>
      {s.mode === 'local' && <p className="settings-note">本地模式仅支持对话；操作电脑需使用自定义在线。</p>}
      {askFull && <FullPermissionDialog onCancel={() => setAskFull(false)} onConfirm={() => { setAskFull(false); void save({ permission: 'full' }) }}/>}
    </section>
  </>
  const voice = <>
    <section>
      <h3>音频设备</h3>
      <AudioDevices settings={s} save={save}/>
    </section>
    <section>
      <h3>语音回复</h3>
      <label className="settings-row"><span>说出回复<small>关掉后 TA 只打字，不说话（当前角色）</small></span><input type="checkbox" checked={s.speak} onChange={e => void save({ speak: e.target.checked })}/></label>
      {s.mode === 'local' && <label className="settings-row"><span>提前准备（更快回复）<small>打开 TooDesktop 后在后台准备，第一次回答更快；会一直占用显存</small></span><input type="checkbox" checked={s.preheat} onChange={e => void save({ preheat: e.target.checked })}/></label>}
    </section>
    <section>
      <h3>叫醒 TA 的词</h3>
      <p className="settings-note">语音聊天时说这个词，TA 才开始听。每个角色各自设置，这里改的是当前角色。</p>
      <label className="settings-row"><span>需要先叫醒 TA<small>关掉后，语音聊天时 TA 一直在听</small></span><input type="checkbox" checked={s.useWake} onChange={e => void save({ useWake: e.target.checked })}/></label>
      <div className="tuling-words">{s.wakeWords.map(w => <span key={w}>{w}{s.wakeWords.length > 1 && <button className="icon-button" aria-label={'删除唤醒词 ' + w} onClick={() => void save({ wakeWords: s.wakeWords.filter(x => x !== w), wakeCustom: true })}><X size={12}/></button>}</span>)}
        {s.wakeWords.length < 8 && <form onSubmit={e => { e.preventDefault(); addWord() }}><input value={word} maxLength={8} placeholder="新的唤醒词" aria-label="新的唤醒词" onChange={e => setWord(e.target.value)}/><button type="submit" disabled={!word.trim()}>添加</button></form>}
      </div>
    </section>
  </>
  const persona = <>
    <section>
      <h3>关于你</h3>
      <UserCard settings={s} save={save}/>
    </section>
    <section>
      <h3>人设模板</h3>
      <p className="settings-note">选一个现成的人设；选「自定义」可以自己写，或说说需求让 AI 帮你写。</p>
      <div className="tuling-personas">{tulingPersonas.map(p => <button key={p.id} className={s.persona === p.id ? 'selected' : ''} aria-pressed={s.persona === p.id} onClick={() => void save({ persona: p.id })}><strong>{p.name}</strong><small>{p.hint}</small></button>)}</div>
      {s.persona === 'custom'
        ? <PersonaEditor value={s.customPersona} custom={custom} setCustom={setCustom} onSave={text => save({ customPersona: text })} onNotice={setNotice}/>
        : <button className="text-button tuling-persona-fork" onClick={() => { const text = personaText(s.persona); setCustom(text); void save({ persona: 'custom', customPersona: text }) }}><Pencil size={13}/>以“{tulingPersonas.find(p => p.id === s.persona)?.name}”为底稿编辑</button>}
    </section>
    <section>
      <h3>记忆<small className="tuling-section-count">{state.memory.count}</small></h3>
      <label className="settings-row"><span>主动问候<small>久未对话时由角色先开口，每天最多两次</small></span><input type="checkbox" checked={s.greetings} onChange={e => void save({ greetings: e.target.checked })}/></label>
      <MemoryPanel state={state}/>
    </section>
    <section>
      <h3>自定义动作</h3>
      <p className="settings-note">为图零零添加动作视频，对话中提到动作名称即可触发。</p>
      <div className="tuling-actions">
        {s.customActions.map(a => { const asset = assets.find(x => x.id === a.assetId); return <div key={a.id} className={`tuling-action ${asset ? '' : 'missing'}`}>
          {asset ? <img src={asset.thumbnail} alt=""/> : <span className="tuling-action-gone">视频已删除</span>}
          <strong>{a.label}</strong>
          <button className="icon-button" aria-label={`删除动作 ${a.label}`} title="删除" onClick={() => void window.too.tuling({ type: 'action-remove', id: a.id }).then(r => { if (r.ok) setState(newer(r.state)) })}><Trash2 size={14}/></button>
        </div> })}
        <button className="tuling-action-add" onClick={() => setPicking(true)}><Sparkles size={15}/>添加动作</button>
      </div>
    </section>
  </>
  return <div className="tuling-settings">
    {part === 'way' ? runWay : part === 'voice' ? voice : persona}
    {picking && <AssetPicker title="选择动作视频" confirm="下一步" assets={assets} onClose={() => setPicking(false)} onPick={([a]) => { setPicking(false); setTeach(a.asset) }}/>}
    {teach && <TeachActionDialog asset={teach} onClose={() => setTeach(undefined)} onDone={label => { setTeach(undefined); setNotice(`已添加动作“${label}”。`); void refresh() }}/>}
    {notice && <p className="settings-notice" role="status">{notice}</p>}
  </div>
}

function OnlineForm({ onDone }: { onDone(message?: string): void }) {
  const [service, setService] = useState<string>(onlineServices[0].id)
  const preset = onlineServices.find(x => x.id === service)!
  const [name, setName] = useState<string>(preset.name), [baseUrl, setBaseUrl] = useState<string>(preset.baseUrl), [model, setModel] = useState<string>(preset.model), [key, setKey] = useState('')
  const [error, setError] = useState('')
  function pick(id: string) { const p = onlineServices.find(x => x.id === id)!; setService(id); setName(p.id === 'custom' ? '' : p.name); setBaseUrl(p.baseUrl); setModel(p.model) }
  async function save() {
    setError('')
    const r = await window.too.tuling({ type: 'online-save', name: name || model, baseUrl, model, apiKey: key || undefined })
    if (r.ok) onDone('已添加，并切换到在线回答。'); else setError(r.error)
  }
  return <form className="tuling-online-form" onSubmit={e => { e.preventDefault(); void save() }}>
    <label>服务<Select aria-label="在线服务" value={service} onChange={e => pick(e.target.value)}>{onlineServices.map(x => <option key={x.id} value={x.id}>{x.name}</option>)}</Select></label>
    {service === 'custom' && <><label>名称<input value={name} maxLength={60} onChange={e => setName(e.target.value)} placeholder="例如：我的模型"/></label><label>接口地址<input value={baseUrl} onChange={e => setBaseUrl(e.target.value)} placeholder="https://…/v1"/></label></>}
    <label>模型<input value={model} onChange={e => setModel(e.target.value)} placeholder="模型名称"/></label>
    <label>API Key<input type="password" value={key} onChange={e => setKey(e.target.value)} placeholder="API Key（加密保存在本机）"/></label>
    {error && <p className="settings-notice error">{error}</p>}
    <div className="settings-actions"><button type="submit" className="primary" disabled={!baseUrl || !model || !key}>保存</button><button type="button" onClick={() => onDone()}>取消</button></div>
  </form>
}

/** 自定义: write it yourself, or give a direction and let the chat model draft it; nothing changes until 保存. */
function PersonaEditor({ value, custom, setCustom, onSave, onNotice }: { value: string; custom: string; setCustom(text: string): void; onSave(text: string): Promise<void>; onNotice(text: string): void }) {
  const [before, setBefore] = useState<string>()
  /** R039: one box for what the user wants; the written persona goes straight into the field below. */
  async function write(need: string) {
    onNotice('')
    const r = await window.too.tuling({ type: 'persona-draft', idea: need })
    if (!r.ok) throw new Error(r.error)
    if (!r.draft) throw new Error('模型没有写出内容，请换个说法再试')
    setBefore(custom); setCustom(r.draft); onNotice('写好了，看看哪里想改，改完点“保存设定”。')
  }
  return <div className="tuling-persona-editor">
    <AiAssist placeholder="说说你想要什么样的 TA，比如：内向、细心、喜欢游戏的猫系女生" onWrite={write} onUndo={() => { if (before !== undefined) { setCustom(before); setBefore(undefined) } }}/>
    <label className="settings-row column">TA 的设定<textarea rows={8} maxLength={4000} value={custom} aria-label="TA 的设定" placeholder="以第二人称描述设定，例如“你是……”" onChange={e => setCustom(e.target.value)}/></label>
    <div className="settings-actions"><button className="primary" disabled={!custom.trim() || custom === value} onClick={() => void onSave(custom.trim()).then(() => onNotice('设定已保存，下一句就按新设定说话。'))}>保存设定</button>{custom !== value && <button onClick={() => setCustom(value)}>撤销修改</button>}<small>{custom.length} / 4000</small></div>
  </div>
}

/** 你的资料: how she calls the user and what she knows about them (every character uses it). */
function UserCard({ settings, save }: { settings: Settings; save(patch: Partial<Settings>): Promise<void> }) {
  const [name, setName] = useState(settings.userName), [profile, setProfile] = useState(settings.userProfile)
  useEffect(() => { setName(settings.userName); setProfile(settings.userProfile) }, [settings.userName, settings.userProfile])
  return <div className="tuling-user-card">
    <label className="settings-row"><span>TA 怎么叫你<small>留空时 TA 不会特别称呼你</small></span><input value={name} maxLength={12} aria-label="称呼" onChange={e => setName(e.target.value)} onBlur={() => name.trim() !== settings.userName && void save({ userName: name.trim() })}/></label>
    <label className="settings-row column">说说你自己<textarea rows={3} maxLength={300} value={profile} aria-label="说说你自己" placeholder="你的职业、作息、兴趣，TA 聊天时会记得" onChange={e => setProfile(e.target.value)} onBlur={() => profile.trim() !== settings.userProfile && void save({ userProfile: profile.trim() })}/></label>
  </div>
}
