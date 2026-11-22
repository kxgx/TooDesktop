import { useEffect, useState } from 'react'
import { Cloud, Cpu, KeyRound, Play } from 'lucide-react'
import { onlineVoiceServices, type TulingOnlineSpeech } from '../../../../packages/contracts/tuling.ts'
import { Select } from './ui/select.tsx'

const copy = {
  asr: { title: '听懂你说话', local: '用本机的识别模型，不联网（在“模型”里放好）', online: '用你自己的在线语音识别服务', model: 'asrModel', test: '测试识别' },
  tts: { title: 'TA 的声音', local: '图零零自己的声音，在本机合成（在“模型”里放好）', online: '用你自己的在线语音合成服务', model: 'ttsModel', test: '试听' },
} as const

/**
 * 本地 / 在线 for one half of voice chat. 在线 speaks the OpenAI audio protocol, so besides the presets any
 * service with the same endpoints works (自定义). The key goes to the main process and is never shown again.
 */
export function OnlineSpeechSettings({ which, value, hasKey, onSave, onNotice }: {
  which: 'asr' | 'tts'; value: TulingOnlineSpeech; hasKey: boolean
  onSave(next: TulingOnlineSpeech): Promise<void>; onNotice(text: string): void
}) {
  const text = copy[which]
  const [draft, setDraft] = useState(value), [key, setKey] = useState(''), [testing, setTesting] = useState(false)
  useEffect(() => setDraft(value), [value.mode, value.service, value.baseUrl, value.model, value.voice])  // eslint-disable-line react-hooks/exhaustive-deps
  const field = (name: 'baseUrl' | 'model' | 'voice') => ({ value: draft[name], onChange: (e: React.ChangeEvent<HTMLInputElement>) => setDraft({ ...draft, [name]: e.target.value }), onBlur: () => { if (draft[name] !== value[name]) void onSave(draft) } })
  function choose(service: string) {
    const preset = onlineVoiceServices.find(s => s.id === service)
    const next = preset && preset.id !== 'custom' ? { ...draft, service, baseUrl: preset.baseUrl, model: preset[text.model], voice: which === 'tts' ? preset.voice : '' } : { ...draft, service }
    setDraft(next); void onSave(next)
  }
  /** 在线 starts from the chosen (or first) preset, so the fields are filled in at once. */
  function goOnline() {
    const p = onlineVoiceServices.find(s => s.id === value.service) ?? onlineVoiceServices[0]
    const next: TulingOnlineSpeech = { ...value, mode: 'online', ...(!value.baseUrl ? { service: p.id, baseUrl: p.baseUrl, model: p[text.model], voice: which === 'tts' ? p.voice : '' } : {}) }
    setDraft(next); void onSave(next)
  }
  async function saveKey() {
    const r = await window.too.tuling({ type: 'voice-key', which, key })
    setKey(''); onNotice(r.ok ? (key.trim() ? '密钥已保存。' : '密钥已清除。') : r.error)
  }
  async function test() {
    setTesting(true); onNotice('')
    try {
      const r = await window.too.tuling({ type: 'voice-test', which })
      if (!r.ok) { onNotice(r.error); return }
      if (r.speechUrl) await new Audio(r.speechUrl).play().catch(() => onNotice('声音合成好了，但没能播放，请检查系统音量和输出设备。'))
      else onNotice(`识别结果：${r.detail || ''}`)
    } finally { setTesting(false) }
  }
  return <div className="tuling-voice-source">
    <h4>{text.title}</h4>
    <div className="settings-choices two">
      <button className={value.mode === 'local' ? 'selected' : ''} aria-pressed={value.mode === 'local'} onClick={() => void onSave({ ...value, mode: 'local' })}><Cpu size={18}/><strong>本地</strong><small>{text.local}</small></button>
      <button className={value.mode === 'online' ? 'selected' : ''} aria-pressed={value.mode === 'online'} onClick={() => goOnline()}><Cloud size={18}/><strong>在线</strong><small>{text.online}</small></button>
    </div>
    {value.mode === 'online' && <div className="tuling-voice-online">
      <label className="settings-row">服务商<Select aria-label={`${text.title}的服务商`} value={draft.service} onChange={e => choose(e.target.value)}>{onlineVoiceServices.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}</Select></label>
      <label className="settings-row column">接口地址<input aria-label={`${text.title}的接口地址`} placeholder="https://…/v1" {...field('baseUrl')}/></label>
      <label className="settings-row column">模型<input aria-label={`${text.title}的模型`} placeholder="服务商提供的模型名" {...field('model')}/></label>
      {which === 'tts' && <label className="settings-row column">音色<input aria-label="TA 的声音的音色" placeholder="可选" {...field('voice')}/></label>}
      <form className="tuling-voice-key" onSubmit={e => { e.preventDefault(); void saveKey() }}>
        <KeyRound size={15}/><input type="password" autoComplete="off" aria-label={`${text.title}的 API Key`} placeholder={hasKey ? '已保存，输入新的可替换；留空保存可清除' : '粘贴 API Key'} value={key} onChange={e => setKey(e.target.value)}/>
        <button type="submit">{hasKey && !key.trim() ? '清除' : '保存'}</button>
      </form>
      <p className="settings-note">{which === 'asr' ? '兼容 OpenAI 语音识别接口（POST /audio/transcriptions）' : '兼容 OpenAI 语音合成接口（POST /audio/speech，WAV 输出）'}</p>
      <button className="text-button" disabled={testing || !value.baseUrl || !value.model} onClick={() => void test()}><Play size={14}/>{testing ? '正在测试…' : text.test}</button>
    </div>}
  </div>
}
