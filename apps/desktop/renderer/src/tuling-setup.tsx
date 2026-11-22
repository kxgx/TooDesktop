import { useEffect, useRef, useState } from 'react'
import { CheckCircle2, CircleAlert, Cloud, Cpu, ExternalLink, KeyRound, Loader2, Mic, Play, Volume2 } from 'lucide-react'
import { onlineVoiceServices, type TulingHardware, type TulingModel, type TulingSettings, type TulingState } from '../../../../packages/contracts/tuling.ts'
import { Select } from './ui/select.tsx'
import { audioDeviceId, speakerNames, useSpeaker } from './audio-devices.ts'

// ---------- 运行方式 (shared by 设置 → 对话与语音 and the first-run setup) ----------
export type Way = 'local' | 'online'
/** 自定义在线 when chat, recognition and her voice all use the user's own services; anything else counts as 本地. */
export const currentWay = (s: TulingSettings): Way => s.mode === 'online' && s.asr.mode === 'online' && s.tts.mode === 'online' ? 'online' : 'local'
/**
 * The settings that switch chat, recognition and voice to one way at once. 自定义在线 needs a connection and both speech
 * keys from an earlier setup. Without them there is nothing to switch to yet (undefined): OnlineQuickSetup sets it up.
 */
export function wayPatch(way: Way, s: TulingSettings, voiceKeys: TulingState['voiceKeys'] | undefined, models: TulingModel[]): Partial<TulingSettings> | undefined {
  if (way === 'local') return { mode: 'local', asr: { ...s.asr, mode: 'local' }, tts: { ...s.tts, mode: 'local' } }
  if (!models.length || !voiceKeys?.asr || !voiceKeys.tts || !s.asr.baseUrl || !s.tts.baseUrl) return undefined
  return { mode: 'online', modelId: models.some(m => m.id === s.modelId) ? s.modelId : models[0].id, asr: { ...s.asr, mode: 'online' }, tts: { ...s.tts, mode: 'online' } }
}
/** Which way suits this PC: 本地 once its chat model is in place, 自定义在线 on a PC without a usable GPU. */
export function recommendedWay(hardware: TulingHardware | undefined, localReady: boolean): Way | undefined {
  if (localReady) return 'local'
  if (hardware && (hardware.vramGb ?? 0) < 8) return 'online'
  return undefined
}
const ways = [
  { id: 'local' as const, name: '本地', hint: '在本机运行，不联网，无使用费用；需下载模型', icon: Cpu },
  { id: 'online' as const, name: '自定义在线', hint: '使用自己的在线服务，需自行申请 API Key', icon: Cloud },
]
export const wayName = (way: Way) => ways.find(w => w.id === way)!.name
export function WayChoice({ value, onChange, recommended }: { value: Way; onChange(way: Way): void; recommended?: Way }) {
  return <div className="settings-choices two tuling-way">
    {ways.map(w => <button key={w.id} className={value === w.id ? 'selected' : ''} aria-pressed={value === w.id} onClick={() => onChange(w.id)}>
      <w.icon size={22}/><strong>{w.name}{recommended === w.id && <span className="tuling-way-badge">推荐</span>}</strong><small>{w.hint}</small>
    </button>)}
  </div>
}

/** One key for everything: a provider that serves chat, recognition and speech over OpenAI-compatible APIs. */
const providers = [
  { id: 'siliconflow', name: '硅基流动（推荐）', hint: '国内可用 · 一个 Key 覆盖对话与语音', baseUrl: 'https://api.siliconflow.cn/v1', chat: 'deepseek-ai/DeepSeek-V3', keyUrl: 'https://cloud.siliconflow.cn/account/ak' },
  { id: 'openai', name: 'OpenAI', hint: '需可访问 OpenAI · 一个 Key 覆盖对话与语音', baseUrl: 'https://api.openai.com/v1', chat: 'gpt-4.1-mini', keyUrl: 'https://platform.openai.com/api-keys' },
] as const
type Step = { label: string; state: 'wait' | 'run' | 'ok' | 'fail'; detail?: string }

/**
 * 在线 in one step: pick the provider, paste one key, press the button. It saves the chat connection and both
 * speech services with that key, switches all three to 在线 and tries each one, showing what worked.
 */
export function OnlineQuickSetup({ settings, models, onDone }: { settings: TulingSettings; models: TulingModel[]; onDone(state: TulingState): void }) {
  const [provider, setProvider] = useState<(typeof providers)[number]['id']>('siliconflow'), [key, setKey] = useState('')
  const [steps, setSteps] = useState<Step[]>([]), [busy, setBusy] = useState(false)
  const p = providers.find(x => x.id === provider)!, voice = onlineVoiceServices.find(s => s.id === provider)!
  const existing = models.find(m => m.baseUrl === p.baseUrl)
  async function run() {
    setBusy(true)
    const list: Step[] = [{ label: '对话', state: 'run' }, { label: 'TA 的声音', state: 'wait' }, { label: '听懂你说话', state: 'wait' }]
    const show = (i: number, patch: Partial<Step>) => { list[i] = { ...list[i], ...patch }; setSteps([...list]) }
    setSteps([...list])
    try {
      const saved = await window.too.tuling({ type: 'online-save', ...(existing ? { id: existing.id } : {}), name: p.name.replace('（推荐）', ''), baseUrl: p.baseUrl, model: existing?.model || p.chat, ...(key.trim() ? { apiKey: key.trim() } : {}) })
      if (!saved.ok) throw Error(saved.error)
      const modelId = saved.state.settings.modelId
      if (key.trim()) for (const which of ['asr', 'tts'] as const) await window.too.tuling({ type: 'voice-key', which, key: key.trim() })
      const speech = (model: string, v = '') => ({ mode: 'online' as const, service: voice.id, baseUrl: voice.baseUrl, model, voice: v })
      const configured = await window.too.tuling({ type: 'configure', settings: { ...saved.state.settings, mode: 'online', modelId, asr: speech(voice.asrModel), tts: speech(voice.ttsModel, voice.voice) } })
      if (!configured.ok) throw Error(configured.error)
      onDone(configured.state)
      const chat = await window.too.tuling({ type: 'online-test', id: modelId })
      show(0, chat.ok ? { state: 'ok', detail: '能回答了' } : { state: 'fail', detail: chat.error }); show(1, { state: 'run' })
      const tts = await window.too.tuling({ type: 'voice-test', which: 'tts' })
      if (tts.ok && tts.speechUrl) { const audio = new Audio(tts.speechUrl); await useSpeaker(audio, configured.state.settings.speaker); void audio.play().catch(() => {}) }
      show(1, tts.ok ? { state: 'ok', detail: '正在念一句试听' } : { state: 'fail', detail: tts.error }); show(2, { state: 'run' })
      const asr = await window.too.tuling({ type: 'voice-test', which: 'asr' })
      show(2, asr.ok ? { state: 'ok', detail: `识别出：${asr.detail}` } : { state: 'fail', detail: asr.error })
      setKey('')
    } catch (error) { show(list.findIndex(s => s.state === 'run' || s.state === 'wait'), { state: 'fail', detail: error instanceof Error ? error.message : String(error) }) }
    finally { setBusy(false) }
  }
  const allOnline = settings.mode === 'online' && settings.asr.mode === 'online' && settings.tts.mode === 'online'
  return <div className="tuling-quick-online">
    <div className="tuling-provider-choices" role="radiogroup" aria-label="在线服务商">
      {providers.map(x => <button key={x.id} role="radio" aria-checked={provider === x.id} className={provider === x.id ? 'selected' : ''} onClick={() => setProvider(x.id)}><strong>{x.name}</strong><small>{x.hint}</small></button>)}
    </div>
    <form className="tuling-quick-key" onSubmit={e => { e.preventDefault(); void run() }}>
      <label><span><KeyRound size={14}/>API Key</span><input type="password" autoComplete="off" aria-label="在线服务的 API Key" placeholder={existing?.hasKey ? '已保存（输入新值以替换）' : 'API Key'} value={key} onChange={e => setKey(e.target.value)}/></label>
      <a className="text-button" href={p.keyUrl} target="_blank" rel="noreferrer">去{p.name.replace('（推荐）', '')}拿 Key<ExternalLink size={12}/></a>
      <button type="submit" className="primary" disabled={busy || (!key.trim() && !existing?.hasKey)}>{busy ? <><Loader2 size={14} className="spin"/>正在配置…</> : allOnline && existing ? '重新测试' : '一键配好并测试'}</button>
    </form>
    <p className="settings-note">将配置：对话 {existing?.model || p.chat} · 语音识别 {voice.asrModel} · 语音合成 {voice.ttsModel}。按服务商标准计费。</p>
    {steps.length > 0 && <ul className="tuling-quick-steps">{steps.map(s => <li key={s.label} data-state={s.state}>
      {s.state === 'ok' ? <CheckCircle2 size={15}/> : s.state === 'fail' ? <CircleAlert size={15}/> : s.state === 'run' ? <Loader2 size={15} className="spin"/> : <span className="dot"/>}
      <strong>{s.label}</strong><span>{s.detail || (s.state === 'wait' ? '等待' : s.state === 'run' ? '测试中…' : '')}</span></li>)}</ul>}
  </div>
}

/** 麦克风和扬声器: which devices voice chat and the orb use; with a level meter and a test sound. */
export function AudioDevices({ settings, save }: { settings: TulingSettings; save(patch: Partial<TulingSettings>): Promise<void> }) {
  const [mics, setMics] = useState<string[]>([]), [speakers, setSpeakers] = useState<string[]>([])
  const [level, setLevel] = useState<number>(), [error, setError] = useState('')
  const stop = useRef<() => void>(undefined)
  async function refresh() {
    const r = await window.too.tuling({ type: 'microphones' })
    if (r.ok) setMics(r.microphones || []); else setError(r.error)
    setSpeakers(await speakerNames())
  }
  useEffect(() => { void refresh(); navigator.mediaDevices.addEventListener?.('devicechange', refresh); return () => { navigator.mediaDevices.removeEventListener?.('devicechange', refresh); stop.current?.() } }, [])
  async function testMic() {
    if (stop.current) { stop.current(); return }
    setError('')
    try {
      const id = await audioDeviceId('audioinput', settings.microphone)
      const stream = await navigator.mediaDevices.getUserMedia({ audio: id ? { deviceId: { exact: id } } : true })
      const ctx = new AudioContext(), analyser = ctx.createAnalyser(); analyser.fftSize = 512
      ctx.createMediaStreamSource(stream).connect(analyser)
      const data = new Uint8Array(analyser.fftSize); let frame = 0
      const tick = () => { analyser.getByteTimeDomainData(data); let sum = 0; for (const v of data) sum += ((v - 128) / 128) ** 2; setLevel(Math.min(1, Math.sqrt(sum / data.length) * 6)); frame = requestAnimationFrame(tick) }
      tick()
      const timer = setTimeout(() => stop.current?.(), 8000)
      stop.current = () => { cancelAnimationFrame(frame); clearTimeout(timer); stream.getTracks().forEach(t => t.stop()); void ctx.close(); setLevel(undefined); stop.current = undefined }
    } catch (e) { setError('打不开这个麦克风：' + (e instanceof Error ? e.message : String(e))) }
  }
  async function testSpeaker() {
    const ctx = new AudioContext(); await useSpeaker(ctx, settings.speaker)
    const tone = (at: number, hz: number) => { const o = ctx.createOscillator(), g = ctx.createGain(); o.frequency.value = hz; g.gain.setValueAtTime(.0001, ctx.currentTime + at); g.gain.exponentialRampToValueAtTime(.25, ctx.currentTime + at + .02); g.gain.exponentialRampToValueAtTime(.0001, ctx.currentTime + at + .28); o.connect(g).connect(ctx.destination); o.start(ctx.currentTime + at); o.stop(ctx.currentTime + at + .3) }
    tone(0, 660); tone(.3, 880); setTimeout(() => void ctx.close(), 900)
  }
  return <div className="tuling-devices">
    <label className="settings-row"><span><Mic size={15}/>麦克风<small>语音聊天与悬浮球</small></span>
      <Select aria-label="麦克风" value={settings.microphone} onChange={e => { stop.current?.(); void save({ microphone: e.target.value }) }}><option value="">跟随系统默认</option>{[...new Set([...mics, ...(settings.microphone ? [settings.microphone] : [])])].map(m => <option key={m} value={m}>{mics.includes(m) ? m : `${m}（已拔出）`}</option>)}</Select>
    </label>
    <div className="tuling-device-test"><button className="text-button" onClick={() => void testMic()}>{level === undefined ? '测试麦克风' : '停止测试'}</button>{level !== undefined && <><meter aria-label="麦克风音量" min={0} max={1} value={level}/><small>正在监听</small></>}</div>
    <label className="settings-row"><span><Volume2 size={15}/>扬声器<small>角色语音输出</small></span>
      <Select aria-label="扬声器" value={settings.speaker} onChange={e => void save({ speaker: e.target.value })}><option value="">跟随系统默认</option>{[...new Set([...speakers, ...(settings.speaker ? [settings.speaker] : [])])].map(m => <option key={m} value={m}>{speakers.includes(m) ? m : `${m}（已拔出）`}</option>)}</Select>
    </label>
    <div className="tuling-device-test"><button className="text-button" onClick={() => void testSpeaker()}><Play size={13}/>播放测试音</button></div>
    {error && <p className="settings-notice" role="alert">{error}</p>}
  </div>
}
