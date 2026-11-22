import { useEffect, useState, type DragEvent } from 'react'
import { ArrowLeft, ArrowRight, Check, Cpu, Loader2 } from 'lucide-react'
import type { TulingHardware, TulingModel, TulingSettings, TulingState } from '../../../../packages/contracts/tuling.ts'
import type { Command, Snapshot } from '../../../../packages/contracts/index.ts'
import brandIcon from '../../../../resources/branding/icon-128.png'
import { ModelGuide } from './model-guide.tsx'
import { newer } from './tuling-chat.tsx'
import { AudioDevices, OnlineQuickSetup, WayChoice, currentWay, recommendedWay, wayName, wayPatch, type Way } from './tuling-setup.tsx'
import { CharacterWizard } from './character-wizard.tsx'
import './setup-wizard.css'

const steps = [
  { id: 'way', name: '运行方式' },
  { id: 'connect', name: '模型与服务' },
  { id: 'audio', name: '音频设备' },
  { id: 'character', name: '你的角色' },
  { id: 'finish', name: '完成' },
] as const
type StepId = (typeof steps)[number]['id']
type LocalModels = { ready: number; total: number; chat: boolean }
const message = (error: unknown) => error instanceof Error ? error.message : String(error)

/** Whether the first-run setup should show: undefined while the answer is on its way. */
export function useSetupNeeded() {
  const [needed, setNeeded] = useState<boolean>()
  useEffect(() => {
    let rev = -1
    const take = (state: TulingState) => { if (state.rev >= rev) { rev = state.rev; setNeeded(!state.settings.setupDone) } }
    void window.too.tuling({ type: 'state' }).then(r => { if (r.ok) take(r.state); else setNeeded(false) }, () => setNeeded(false))
    return window.too.subscribe(e => { if (e.type === 'tuling') take(e.state) })
  }, [])
  return needed
}

/**
 * First-run setup, full-window until it is finished or skipped (settings.setupDone): 运行方式 → 模型与服务
 * (本地: what to download and where it goes; 自定义在线: one key for chat and voice) → 音频设备 →
 * 你的角色 (create one, or start with 图零零) → 完成. Each step saves through the same commands as 设置 → 运行方式,
 * which can run this again.
 */
export function SetupWizard({ snapshot, request }: { snapshot: Snapshot; request(command: Command, message?: string): Promise<unknown> }) {
  const [state, setState] = useState<TulingState>(), [models, setModels] = useState<TulingModel[]>([])
  const [hardware, setHardware] = useState<TulingHardware>(), [local, setLocal] = useState<LocalModels>()
  const [step, setStep] = useState<StepId>('way'), [way, setWay] = useState<Way>()
  const [name, setName] = useState<string>(), [busy, setBusy] = useState(false), [error, setError] = useState('')
  const [incoming, setIncoming] = useState<string[]>()
  const [creating, setCreating] = useState(false)
  async function refresh() {
    const [m, status] = await Promise.all([window.too.tuling({ type: 'models' }), window.too.tuling({ type: 'model-status' })])
    if (m.ok) { setState(newer(m.state)); setModels(m.models || []) }
    if (status.ok) { const files = status.files || []; setHardware(status.hardware); setLocal({ ready: files.filter(f => f.ready).length, total: files.length, chat: !!files.find(f => f.id === 'llm')?.ready }) }
  }
  useEffect(() => { void refresh(); return window.too.subscribe(e => { if (e.type === 'tuling') setState(newer(e.state)) }) }, [])
  useEffect(() => { if (step === 'finish') void refresh() }, [step])
  if (!state) return <div className="loading"><Loader2 size={20} className="spin"/></div>
  const s = state.settings, index = steps.findIndex(x => x.id === step)
  const recommended = recommendedWay(hardware, !!local?.chat)
  // With no usable local model yet, the recommended way is both the badge and the selection.
  const shown: Way = way ?? (currentWay(s) !== 'local' ? currentWay(s) : recommended ?? 'local')
  async function save(patch: Partial<TulingSettings>) {
    const r = await window.too.tuling({ type: 'configure', settings: { ...s, ...patch } })
    if (!r.ok) throw Error(r.error)
    setState(newer(r.state))
  }
  async function act(work: () => Promise<void>) {
    setBusy(true); setError('')
    try { await work() } catch (e) { setError(message(e)) } finally { setBusy(false) }
  }
  /** 本地 is applied as the step is left; 自定义在线 switches at once when set up before, else 模型与服务 sets it up. */
  // 下一步 on the first page is the same as clicking the selected card.
  const next = () => step === 'way' ? pick(shown) : act(async () => {
    if (step === 'finish') { await save({ setupDone: true, userName: (name ?? s.userName).trim() }); return }
    setStep(steps[index + 1].id)
  })
  /** 选了就带到下一步: 本地 / 自定义在线 open their setup page. */
  function pick(next: Way) {
    setError('')
    setWay(next)
    void act(async () => { const patch = wayPatch(next, s, state!.voiceKeys, models); if (patch) await save(patch); setStep('connect') })
  }
  const connected = shown === 'local' || currentWay(s) === 'online'
  const model = models.find(m => m.id === s.modelId)
  const content: Record<StepId, { title: string; lead: string; body: React.ReactNode }> = {
    way: {
      title: '欢迎使用 TooDesktop', lead: '选择角色的运行方式，之后可在“设置 → 运行方式”中更改。',
      body: <>
        <WayChoice value={shown} recommended={recommended} onChange={pick}/>
        {hardware && <p className="setup-hw"><Cpu size={13}/>本机：{hardware.gpu ? `${hardware.gpu} · ${hardware.vramGb} GB 显存` : '未检测到可用显卡'}{hardware.ramGb ? ` · ${hardware.ramGb} GB 内存` : ''}</p>}
      </>,
    },
    connect: shown === 'local'
      ? { title: '准备本地模型', lead: '点「开始下载」会自动下载并装好需要的模型，不用自己找文件。没下完也可以先往下走，以后在“设置 → 模型”里继续。', body: <ModelGuide incoming={incoming} onIncoming={() => setIncoming(undefined)}/> }
      : { title: '连接在线服务', lead: '选择服务商并填写 API Key，将同时配置对话、语音识别与语音合成。', body: <OnlineQuickSetup settings={s} models={models} onDone={done => { setState(newer(done)); void refresh() }}/> },
    audio: { title: '音频设备', lead: '选择语音聊天与悬浮球使用的麦克风和扬声器。', body: <AudioDevices settings={s} save={patch => save(patch).catch(e => setError(message(e)))}/> },
    character: creating
      ? { title: '创建你的角色', lead: '', body: <CharacterWizard embedded snapshot={snapshot} request={request} onClose={() => { setCreating(false); setStep('finish') }}/> }
      : { title: '你的角色', lead: 'TooDesktop 的聊天、桌面和声音都属于一个角色。你可以创建自己的角色，也可以先使用默认角色图零零，以后在主页角色栏点「新建角色」再创建。', body: <div className="setup-character-choice">
          <button className="primary" onClick={() => setCreating(true)}>创建我的角色</button>
          <button onClick={() => setStep('finish')}>先用图零零</button>
        </div> },
    finish: {
      title: '配置完成', lead: '确认以下配置。所有项目均可在“设置”中修改。',
      body: <>
        <label className="settings-row setup-name"><span>称呼<small>TA 怎么叫你，可以不填</small></span><input value={name ?? s.userName} maxLength={12} aria-label="称呼" placeholder="比如：小明" onChange={e => setName(e.target.value)}/></label>
        <dl className="setup-summary">
          <dt>运行方式</dt><dd>{wayName(currentWay(s))}</dd>
          <dt>当前角色</dt><dd>{snapshot.characters?.list.find(c => c.id === snapshot.characters?.active)?.name ?? '图零零'}</dd>
          <dt>对话</dt><dd>{s.mode === 'online' ? model ? `${model.name} · ${model.model}` : '在线' : local?.chat ? '本地模型' : '本地模型（未就绪）'}</dd>
          <dt>语音识别</dt><dd>{s.asr.mode === 'online' ? s.asr.model : '本地'}</dd>
          <dt>语音合成</dt><dd>{s.tts.mode === 'online' ? s.tts.model : '本地'}</dd>
          {currentWay(s) === 'local' && local && <><dt>本地模型</dt><dd>已就绪 {local.ready} / {local.total}</dd></>}
          <dt>麦克风</dt><dd>{s.microphone || '系统默认'}</dd>
          <dt>扬声器</dt><dd>{s.speaker || '系统默认'}</dd>
        </dl>
      </>,
    },
  }
  const page = content[step]
  /** Files dropped anywhere while the model list is open go to it; other drops do nothing here. */
  function drop(e: DragEvent) {
    if (e.defaultPrevented) return
    e.preventDefault()
    if (step !== 'connect' || shown !== 'local') return
    const paths = [...e.dataTransfer.files].map(f => window.too.filePath(f)).filter(Boolean)
    if (paths.length) setIncoming(paths)
  }
  return <div className="setup-wizard" role="dialog" aria-modal="true" aria-labelledby="setup-title" onDragOver={e => { if (e.dataTransfer.types.includes('Files')) e.preventDefault() }} onDrop={drop}>
    <header className="setup-head">
      <div className="wordmark"><img src={brandIcon} alt=""/><span>TooDesktop</span></div>
      <ol className="setup-steps" aria-label="配置步骤">{steps.map((x, i) => <li key={x.id} data-state={i < index ? 'done' : i === index ? 'current' : 'todo'} aria-current={i === index ? 'step' : undefined}>
        <span className="setup-step-mark">{i < index ? <Check size={12}/> : i + 1}</span><span className="setup-step-name">{x.name}</span>
      </li>)}</ol>
    </header>
    <main className="setup-body">
      <section className="setup-card">
        <header><h1 id="setup-title">{page.title}</h1><p>{page.lead}</p></header>
        {page.body}
        {error && <p className="settings-notice error" role="alert">{error}</p>}
      </section>
    </main>
    {!creating && <footer className="setup-foot">
      {step !== 'finish' ? <button className="text-button" disabled={busy} onClick={() => void act(() => save({ setupDone: true }))}>跳过，稍后设置</button> : <span/>}
      <div>
        {index > 0 && <button disabled={busy} onClick={() => { setError(''); setStep(steps[index - 1].id) }}><ArrowLeft size={14}/>上一步</button>}
        {step === 'connect' && !connected && <small className="setup-skip-note">可以先跳过，之后在 设置 → 运行方式 里配置</small>}
        {step !== 'character' && <button className="primary" disabled={busy} onClick={() => void next()}>
          {busy ? <Loader2 size={14} className="spin"/> : null}{step === 'finish' ? '开始使用' : '下一步'}{step !== 'finish' && !busy && <ArrowRight size={14}/>}
        </button>}
      </div>
    </footer>}
  </div>
}
