import { nextIdleIndex } from '../../../../packages/core/idle-order.ts'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, Check, ChevronDown, Copy, Download, Globe, Mic, MicOff, Settings2, Square, Trash2, X } from 'lucide-react'
import { visibleCharacterOutfits } from '../../../../packages/core/character-catalog.ts'
import { characterArt } from './character-art.ts'
import type { TulingClip, TulingClips, TulingCommand, TulingModelFile, TulingState } from '../../../../packages/contracts/tuling.ts'
import { tulingPersonas } from '../../../../packages/contracts/tuling.ts'
import { useTulingSpeaking, useTulingSpeakingLine } from './tuling-voice-player.tsx'
import { ConfirmCard, PermissionSwitch } from './tuling-permission.tsx'
import { CharacterAvatar } from './character-bar.tsx'
import { MemoryIntro, MemoryNoteLine } from './tuling-memory.tsx'
import type { CharacterSummary } from '../../../../packages/contracts/characters.ts'
import type { Snapshot } from '../../../../packages/contracts/index.ts'
import './tuling-chat.css'

const phaseLabel: Record<TulingState['phase'], string> = { off: '语音未开启', sleeping: '等待唤醒', awake: '聆听中', hearing: '正在识别…', thinking: '思考中…', speaking: '回复中' }

/** Keep whichever state is newer: a command's reply can arrive after the event that already carried its result. */
export const newer = (next: TulingState) => (prev: TulingState | undefined) => !prev || next.rev >= prev.rev ? next : prev

function useTuling() {
  const [state, setState] = useState<TulingState>()
  const [clips, setClips] = useState<TulingClips>()
  useEffect(() => {
    void window.too.tuling({ type: 'clips' }).then(r => { if (r.ok) { setState(newer(r.state)); setClips(r.clips); void window.too.tuling({ type: 'greet' }) } })
    return window.too.subscribe(event => { if (event.type === 'tuling') setState(newer(event.state)) })
  }, [])
  // Actions taught elsewhere (settings, 用在… menu) or another character change the clips: reload them.
  const taught = (state?.settings.customActions.map(a => a.id + a.assetId).join(',') ?? '') + '|' + (state?.character.id ?? '') + '|' + (state?.character.look ?? '')
  useEffect(() => { if (taught !== undefined) void window.too.tuling({ type: 'clips' }).then(r => { if (r.ok && r.clips) setClips(r.clips) }) }, [taught])
  const run = async (command: TulingCommand) => { const r = await window.too.tuling(command); if (r.ok) setState(newer(r.state)); return r }
  return { state, clips, run, setState }
}

/**
 * Two stacked video elements cross-fade between clips so a switch never shows black. A character without idle
 * videos shows her picture underneath; expression videos play (silently) with the line that carries them.
 */
function Stage({ clips, state }: { clips: TulingClips; state: TulingState }) {
  const a = useRef<HTMLVideoElement>(null), b = useRef<HTMLVideoElement>(null)
  const front = useRef<'a' | 'b'>('a'), idleIndex = useRef(0), idleStreak = useRef(1)
  const [visible, setVisible] = useState<'a' | 'b' | null>('a')
  const all = useMemo(() => [...clips.idle, clips.sleep, clips.wake, ...clips.actions, ...clips.keywords, ...(clips.expressions ?? [])].filter(Boolean) as TulingClip[], [clips])
  const sleeping = state.phase === 'sleeping'
  const line = useTulingSpeakingLine()
  function rest() { return sleeping && clips.sleep ? clips.sleep : clips.idle[idleIndex.current % Math.max(1, clips.idle.length)] }
  /** R045: the idle loops in random order (never one three times in a row); sleeping plays the sleep loop. */
  function nextIdle() { if (sleeping && clips.sleep) return clips.sleep; const list = clips.idle; if (!list.length) return undefined; const next = nextIdleIndex(list.length, idleIndex.current % list.length, idleStreak.current); idleIndex.current = next.index; idleStreak.current = next.streak; return list[next.index] }
  /** fadeIn (R045): the outgoing clip's cross-fade — both play while one fades in over the other (no black frame). */
  function play(clip: TulingClip | undefined, once: boolean, muted = !once, fadeIn?: number) {
    if (!clip) { if (!clips.idle.length) setVisible(null); return }   // nothing to loop: her picture shows
    const next = front.current === 'a' ? b.current : a.current
    if (!next) return
    const target: 'a' | 'b' = front.current === 'a' ? 'b' : 'a'
    const out = front.current === 'a' ? a.current : b.current
    // The incoming clip fades in on top; the outgoing one stays fully visible under it until then (no dip, no black).
    next.style.zIndex = '2'; next.style.transitionDuration = fadeIn ? `${fadeIn}s` : ''; next.style.transitionDelay = ''
    if (out) { out.style.zIndex = '1'; out.style.transitionDuration = fadeIn ? '0s' : ''; out.style.transitionDelay = fadeIn ? `${fadeIn}s` : '' }
    next.onloadedmetadata = () => { next.currentTime = clip.start || 0; void next.play().catch(() => {}) }
    next.onplaying = () => { if (front.current !== target || visible === null) { front.current = target; setVisible(target) } }
    let finished = false
    const done = () => { if (finished || front.current !== target) return; finished = true; play(once ? rest() : nextIdle(), false, undefined, clip.fade) }
    // A clip with fade hands over that long before its end (timeupdate comes about 4 times a second, hence the margin).
    next.ontimeupdate = () => { const end = clip.end > 0 ? clip.end : next.duration; if (Number.isFinite(end) && next.currentTime >= end - (clip.fade ? clip.fade + 0.12 : 0.05) && (clip.end > 0 || clip.fade)) { next.ontimeupdate = null; done() } }
    next.onended = done
    next.muted = muted   // idle loops and expressions are silent; action / keyword / wake clips keep their own sound
    next.src = clip.url
  }
  // React to every new cue (seq changes even when the same clip repeats).
  useLayoutEffect(() => {
    const cue = state.cue
    if (cue.kind === 'idle') play(rest(), false)
    else if (cue.kind === 'sleep') play(clips.sleep ?? clips.idle[0], false)
    else play(all.find(c => c.id === cue.clipId), true, cue.kind === 'expression')
  }, [state.cue.seq]) // eslint-disable-line react-hooks/exhaustive-deps
  // A spoken line with an expression: show it while she says it.
  useEffect(() => { if (line?.clipId) play(all.find(c => c.id === line.clipId), true, true) }, [line?.id]) // eslint-disable-line react-hooks/exhaustive-deps
  return <div className="tuling-stage-video">
    {clips.portrait && <img className="tuling-stage-portrait" src={clips.portrait} alt=""/>}
    <video ref={a} className={visible === 'a' ? 'shown' : ''} playsInline preload="auto"/>
    <video ref={b} className={visible === 'b' ? 'shown' : ''} playsInline preload="auto"/>
  </div>
}

/** What is still missing for chatting in the current mode, re-checked whenever the window gets focus (the user may
 * have just copied model files in). Empty list = ready. */
function useSetup(state: TulingState | undefined) {
  const [files, setFiles] = useState<TulingModelFile[]>()
  useEffect(() => {
    const check = () => void window.too.tuling({ type: 'model-status' }).then(r => { if (r.ok && r.files) setFiles(r.files) })
    check(); window.addEventListener('focus', check)
    return () => window.removeEventListener('focus', check)
  }, [state?.settings.mode])
  if (!state || !files) return { chat: false, items: [] as string[] }
  const need = (id: TulingModelFile['id']) => !files.find(f => f.id === id)?.ready
  const chat = state.settings.mode === 'local' && need('llm')
  const items = [
    chat && '对话模型',
    // Online recognition / voice need no local model; speech detection and the wake word ship with the app.
    state.settings.asr.mode !== 'online' && need('asr') && '语音识别模型',
    need('vad') && '断句模型',
    state.settings.useWake && need('wake') && '唤醒词模型',
    state.settings.speak && state.settings.tts.mode !== 'online' && need('tts') && need('voice') && '语音合成模型',
  ].filter((x): x is string => Boolean(x))
  return { chat, items }
}


/** “今天 16:03” / “昨天 09:12” / “11月10日 20:05” — shown when a conversation picks up again after a while. */
function timeLabel(at: number) {
  const d = new Date(at), now = new Date(), pad = (n: number) => String(n).padStart(2, '0'), hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime()
  const diff = Math.round((day(now) - day(d)) / 86400000)
  return diff === 0 ? `今天 ${hm}` : diff === 1 ? `昨天 ${hm}` : `${d.getMonth() + 1}月${d.getDate()}日 ${hm}`
}
const builtinAvatar = characterArt(visibleCharacterOutfits[0]).cover
/** R059: the current character's face (her picture, cropped to the head), or her name's first character. */
function Avatar({ who }: { who: TulingState['character'] }) {
  if (who.id !== 'tuling' && who.avatar) return <span className="tuling-avatar own" style={{ backgroundImage: `url(${JSON.stringify(who.avatar)})` }} aria-hidden="true"/>
  const picture = who.id === 'tuling' ? builtinAvatar : who.portrait
  return picture ? <span className="tuling-avatar" style={{ backgroundImage: `url(${JSON.stringify(picture)})` }} aria-hidden="true"/>
    : <span className="tuling-avatar letter" aria-hidden="true">{who.name.slice(0, 1)}</span>
}

function CopyButton({ text }: { text: string }) {
  const [done, setDone] = useState(false)
  return <button className="tuling-copy icon-button" title={done ? '已复制' : '复制'} aria-label="复制这条消息" onClick={() => void navigator.clipboard.writeText(text).then(() => { setDone(true); setTimeout(() => setDone(false), 1500) })}>{done ? <Check size={13}/> : <Copy size={13}/>}</button>
}

type Row = { kind: 'time'; key: string; label: string } | { kind: 'msg'; key: string; m: TulingState['messages'][number]; first: boolean } | { kind: 'memory'; key: string; note: TulingState['memory']['notes'][number] }

export function TulingChatPage({ onSettings }: { onSettings(section: 'companion' | 'persona' | 'models'): void }) {
  const { state, clips, run, setState } = useTuling()
  const setup = useSetup(state)
  const [text, setText] = useState('')
  const [dismissed, setDismissed] = useState<string>()
  const [confirmClear, setConfirmClear] = useState(false)
  const [atBottom, setAtBottom] = useState(true)
  const speaking = useTulingSpeaking()
  const list = useRef<HTMLDivElement>(null), box = useRef<HTMLTextAreaElement>(null)
  // Follow new messages only while the reader is at the bottom; reading older ones is not interrupted.
  useEffect(() => { if (atBottom) list.current?.scrollTo({ top: list.current.scrollHeight, behavior: 'smooth' }) }, [state?.messages.length, state?.partial, state?.phase]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (!confirmClear) return; const t = setTimeout(() => setConfirmClear(false), 3000); return () => clearTimeout(t) }, [confirmClear])
  useLayoutEffect(() => { const el = box.current; if (!el) return; el.style.height = 'auto'; el.style.height = Math.min(160, el.scrollHeight) + 'px' }, [text])
  if (!state || !clips) return <div className="tuling-page tuling-loading">正在加载…</div>
  const who = state.character, builtin = who.id === 'tuling'
  const busy = state.phase === 'thinking' || state.phase === 'speaking'
  const persona = tulingPersonas.find(p => p.id === state.settings.persona)
  const subtitle = speaking || (state.phase === 'thinking' && state.partial ? state.partial.slice(-40) : '')
  const error = state.error && state.error !== dismissed ? state.error : undefined
  const errorTarget = error && /模型文件|models\/|放好|放入模型|重新下载|下载说明/.test(error) ? 'models' : 'companion'
  const status = state.phase === 'thinking' ? '正在输入…' : state.phase === 'speaking' ? '正在说话…' : state.listening ? phaseLabel[state.phase] : state.settings.mode === 'online' ? '在线服务' : '本地运行'
  function send(value = text) { const v = value.trim(); if (!v) return; setText(''); setAtBottom(true); void run({ type: 'send', text: v }) }
  const suggestions = ['讲个冷笑话', '今天有点累，陪我聊聊', '你最喜欢什么？', ...clips.actions.slice(0, 2).map(a => a.label).filter((x): x is string => Boolean(x))]
  // Rows: a time divider when talk resumes after 5 minutes; her consecutive replies share one avatar.
  // “TA 记住了…” notes go in time order between the messages (after the reply they came from).
  const rows: Row[] = [], notes = state.memory.notes
  let note = 0
  state.messages.forEach((m, i) => {
    for (; note < notes.length && notes[note].at <= m.at; note++) rows.push({ kind: 'memory', key: 'n' + notes[note].id, note: notes[note] })
    const prev = state.messages[i - 1], gap = !prev || m.at - prev.at > 5 * 60000
    if (gap) rows.push({ kind: 'time', key: 't' + m.id, label: timeLabel(m.at) })
    rows.push({ kind: 'msg', key: m.id, m, first: gap || prev.role !== m.role })
  })
  for (; note < notes.length; note++) rows.push({ kind: 'memory', key: 'n' + notes[note].id, note: notes[note] })
  const lastRole = state.messages.at(-1)?.role
  return <div className="tuling-page">
    <section className="tuling-stage" aria-label={who.name}>
      <Stage clips={clips} state={state}/>
      <div className={`tuling-status ${state.phase}`}><i/>{phaseLabel[state.phase]}</div>
      {subtitle && <div className="tuling-subtitle" aria-live="polite">{subtitle}</div>}
      <div className="tuling-dock">
        {state.listening
          ? <button className="tuling-mic on" onClick={() => void run({ type: 'listen', on: false })}><MicOff size={18}/>结束语音聊天</button>
          : <button className="tuling-mic primary" onClick={() => void run({ type: 'listen', on: true })}><Mic size={18}/>开始语音聊天</button>}
        <button className="tuling-stop" disabled={!busy} title={busy ? '打断当前回答' : '回答时可打断'} onClick={() => void run({ type: 'stop' })}><Square size={13}/>打断</button>
        {state.listening && <span className="tuling-hint">{state.settings.useWake ? `说“${state.settings.wakeWords[0]}”唤醒` : '可直接说话'}</span>}
      </div>
      {error && <div className="tuling-error" role="alert"><span>{error}</span>{/设置|模型|Key|在线/.test(error) && <button className="text-button" onClick={() => onSettings(errorTarget)}>{errorTarget === 'models' ? '下载模型' : '打开设置'}</button>}<button className="icon-button" aria-label="关闭提示" title="关闭" onClick={() => setDismissed(error)}><X size={14}/></button></div>}
    </section>
    <aside className="tuling-chat" aria-label="聊天记录">
      <header>
        <div className="tuling-who"><CharacterSwitch current={who.id} name={who.name} onBeforeSwitch={() => busy ? run({ type: 'stop' }) : Promise.resolve()}/><span className={`tuling-presence ${state.phase}`}><i/>{status}</span></div>
        {builtin && persona && persona.id !== 'tuling' && <button className="tuling-persona" title="更换角色卡" onClick={() => onSettings('persona')}>{persona.name}</button>}
        <PermissionSwitch settings={state.settings} onSaved={next => setState(newer(next))}/>
        <button className="icon-button" title="对话设置" aria-label="对话设置" onClick={() => onSettings('companion')}><Settings2 size={16}/></button>
        {confirmClear
          ? <button className="tuling-clear-confirm" onClick={() => { setConfirmClear(false); void run({ type: 'clear' }) }}>确定清空？</button>
          : <button className="icon-button" title="清空聊天记录" aria-label="清空聊天记录" disabled={!state.messages.length} onClick={() => setConfirmClear(true)}><Trash2 size={16}/></button>}
      </header>
      <div className="tuling-messages" ref={list} onScroll={e => { const el = e.currentTarget; setAtBottom(el.scrollHeight - el.scrollTop - el.clientHeight < 80) }}>
        {!state.messages.length && !state.partial && (setup.items.length
          ? <div className="tuling-setup">
              <strong>{setup.chat ? '尚未配置对话模型' : '语音聊天尚未就绪'}</strong>
              <p>{setup.chat ? '选择一种方式即可开始聊天。' : `文字聊天可正常使用。语音聊天还需要：${setup.items.join('、')}。`}</p>
              <div className="tuling-setup-actions">
                <button className="primary" onClick={() => onSettings('models')}><Download size={15}/>下载本地模型</button>
                {setup.chat && <button onClick={() => onSettings('companion')}><Globe size={15}/>自己配置在线服务</button>}
              </div>
              {setup.chat && <p className="tuling-setup-detail">本地运行需要下载：{setup.items.join('、')}</p>}
            </div>
          : <div className="tuling-empty">
              <strong>{who.greeting || `你好，我是${who.name}`}</strong>
              <p>{builtin && persona && persona.id !== 'tuling' ? `今天是「${persona.name}」的我。` : ''}输入消息、选择话题，或开启语音聊天。</p>
              <div className="tuling-suggestions">{suggestions.map(s => <button key={s} onClick={() => send(s)}>{s}</button>)}</div>
            </div>)}
        {state.messages.length > 0 && setup.items.length > 0 && <div className="tuling-setup-bar" role="status">
          <span>{setup.chat ? '尚未配置对话模型。' : `语音聊天还缺 ${setup.items.length} 个模型。`}</span>
          <button className="text-button" onClick={() => onSettings('models')}>下载本地模型</button>
          {setup.chat && <button className="text-button" onClick={() => onSettings('companion')}>自己配置在线服务</button>}
        </div>}
        {state.memory.intro && !setup.chat && <MemoryIntro onClose={() => void run({ type: 'memory-options', introduced: true })}/>}
        {rows.map(r => r.kind === 'time'
          ? <div key={r.key} className="tuling-time">{r.label}</div>
          : r.kind === 'memory'
          ? <MemoryNoteLine key={r.key} note={r.note} onUndo={() => void run({ type: 'memory-undo', note: r.note.id })}/>
          : <div key={r.key} className={`tuling-row ${r.m.role} ${r.first ? 'first' : ''}`}>
              {r.m.role === 'assistant' && (r.first ? <Avatar who={who}/> : <span className="tuling-avatar-space"/>)}
              <div className={`tuling-bubble ${r.m.role}`}>{r.m.text}</div>
              {r.m.role === 'assistant' && <CopyButton text={r.m.text}/>}
            </div>)}
        {state.partial && <div className={`tuling-row assistant ${lastRole !== 'assistant' ? 'first' : ''}`}>{lastRole !== 'assistant' ? <Avatar who={who}/> : <span className="tuling-avatar-space"/>}<div className="tuling-bubble assistant live">{state.partial}<i className="tuling-caret"/></div></div>}
        {state.notice && <div className="tuling-notice" aria-live="polite">{state.notice}</div>}
        {state.phase === 'thinking' && !state.partial && <div className="tuling-row assistant first"><Avatar who={who}/><div className="tuling-bubble assistant typing"><i/><i/><i/></div></div>}
      </div>
      {!atBottom && <button className="tuling-latest" onClick={() => { setAtBottom(true); list.current?.scrollTo({ top: list.current.scrollHeight, behavior: 'smooth' }) }}><ArrowDown size={14}/>回到最新</button>}
      {state.confirm && <ConfirmCard confirm={state.confirm}/>}
      <form className="tuling-composer" onSubmit={e => { e.preventDefault(); send() }}>
        <div className="tuling-composer-box">
          <textarea ref={box} value={text} rows={1} maxLength={2000} placeholder={`和${who.name}说点什么…`} aria-label="输入消息" onChange={e => setText(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); send() } }}/>
          <div className="tuling-composer-actions">
            <button type="button" className={`icon-button tuling-composer-mic ${state.listening ? 'on' : ''}`} title={state.listening ? '结束语音' : '语音聊天'} aria-label={state.listening ? '结束语音' : '语音聊天'} onClick={() => void run({ type: 'listen', on: !state.listening })}>{state.listening ? <MicOff size={16}/> : <Mic size={16}/>}</button>
            {busy && !text.trim()
              ? <button type="button" className="tuling-send stop" aria-label="停止回答" title="停止回答" onClick={() => void run({ type: 'stop' })}><Square size={12}/></button>
              : <button type="submit" className="tuling-send primary" aria-label="发送" disabled={!text.trim()}><ArrowUp size={16}/></button>}
          </div>
        </div>
        <small>Enter 发送 · Shift+Enter 换行</small>
      </form>
    </aside>
  </div>
}

/**
 * 聊天里切换角色 (R027): the same switch as the home page's character bar. Her own conversation, memory, voice and
 * settings come with her; a reply in progress stops first.
 */
function CharacterSwitch({ current, name, onBeforeSwitch }: { current: string; name: string; onBeforeSwitch(): Promise<unknown> }) {
  const [open, setOpen] = useState(false), [list, setList] = useState<CharacterSummary[]>(), [error, setError] = useState('')
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const away = (e: PointerEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false) }
    document.addEventListener('pointerdown', away); document.addEventListener('keydown', esc)
    return () => { document.removeEventListener('pointerdown', away); document.removeEventListener('keydown', esc) }
  }, [open])
  async function show() {
    if (open) { setOpen(false); return }
    setOpen(true); setError('')
    const r = await window.too.request({ type: 'snapshot' })
    if (r.ok) setList((r.data as Snapshot).characters?.list)
  }
  async function choose(c: CharacterSummary) {
    setOpen(false)
    if (c.id === current) return
    await onBeforeSwitch()
    const r = await window.too.request({ type: 'character.activate', id: c.id })
    if (!r.ok) setError(`没能切换到 ${c.name}`)
  }
  return <div className="tuling-permission tuling-character-switch" ref={root}>
    <button className="tuling-character-button" aria-haspopup="menu" aria-expanded={open} title="切换角色" onClick={() => void show()}><h2>{name}</h2><ChevronDown size={14}/></button>
    {error && <span className="tuling-character-error" role="alert">{error}</span>}
    {open && <div className="tuling-permission-menu" role="menu" aria-label="切换角色">
      {!list ? <span className="tuling-character-loading">正在读取角色…</span> : list.map(c => <button key={c.id} role="menuitemradio" aria-checked={c.id === current} className={c.id === current ? 'active' : ''} onClick={() => void choose(c)}>
        <CharacterAvatar character={c} size={28}/><span><strong>{c.name}</strong><small>{c.builtin ? '内置角色' : `${c.outfits} 套服装`}</small></span>{c.id === current && <Check size={14}/>}
      </button>)}
      <p className="tuling-character-hint">在主页「角色」里新建和管理角色。</p>
    </div>}
  </div>
}
