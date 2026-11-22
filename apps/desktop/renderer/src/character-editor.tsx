import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ArrowLeft, AudioLines, Check, Download, ImagePlus, Mic, Pause, Play, Plus, RefreshCw, Sparkles, Square, Trash2, Undo2, Upload, Wand2, X } from 'lucide-react'
import {
  characterMoodNames, characterMoods, type Character, type CharacterDraft, type CharacterDraftCard, type CharacterExportResult, type CharacterGenerationResult, type CharacterMood,
} from '../../../../packages/contracts/characters.ts'
import { tulingPersonas, type TulingCharacterPrefs, type TulingSettings as Settings, type TulingState } from '../../../../packages/contracts/tuling.ts'
import type { Asset, Command, Snapshot } from '../../../../packages/contracts/index.ts'
import { characterOutfits } from '../../../../packages/core/character-catalog.ts'
import { wakeWordsFor } from '../../../../packages/core/character-prefs.ts'
import { personaText } from '../../../../packages/core/tuling-persona.ts'
import { AssetPicker } from './asset-picker.tsx'
import { CustomOutfitDialog } from './custom-outfit.tsx'
import { friendlyAssetName } from './asset-name.ts'
import { Select } from './ui/select.tsx'
import { Modal } from './ui/dialog.tsx'
import { MemoryPanel } from './tuling-memory.tsx'
import { TulingSettings } from './tuling-settings.tsx'
import { FullPermissionDialog } from './tuling-permission.tsx'
import { AiAssist } from './ai-assist.tsx'
import { toVoiceWav, VoiceRecorder, voiceScript, VOICE_MAX_SECONDS } from './voice-recording.ts'

type Request = (command: Command, message?: string) => Promise<unknown>
/** 角色设置 (R027): who she is, her voice, her memory and what she may do; looks and videos under 更多. */
export type CharacterSection = 'basic' | 'card' | 'voice' | 'memory' | 'prefs' | 'looks' | 'motion' | 'expressions'
const mainSections: { id: CharacterSection; label: string }[] = [
  { id: 'basic', label: '基本' }, { id: 'card', label: '人设' }, { id: 'voice', label: '声音' }, { id: 'memory', label: '记忆' }, { id: 'prefs', label: 'TA 能做多少事' },
]
const moreSections: { id: CharacterSection; label: string }[] = [{ id: 'looks', label: '立绘和服装' }, { id: 'motion', label: '动作视频' }, { id: 'expressions', label: '表情' }]
const blank = (): CharacterDraft => ({ name: '', source: { description: '' }, card: { persona: '', greeting: '', examples: [] }, clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: false })
const fromCharacter = ({ createdAt: _created, ...c }: Character): CharacterDraft => structuredClone(c)
export const DISCLAIMER = '我确认上传或生成的图片、视频、声音与设定仅用于个人非商业用途；涉及他人作品或肖像的，已取得授权或属于合理使用，相关责任由本人承担。'
const newer = (next: TulingState) => (prev: TulingState | undefined) => !prev || next.rev >= prev.rev ? next : prev

/** The chat's state (her settings while she is active, her memory). */
function useTulingState() {
  const [state, setState] = useState<TulingState>()
  useEffect(() => {
    void window.too.tuling({ type: 'state' }).then(r => { if (r.ok) setState(newer(r.state)) })
    return window.too.subscribe(e => { if (e.type === 'tuling') setState(newer(e.state)) })
  }, [])
  return [state, (next: TulingState) => setState(newer(next))] as const
}

/**
 * Her own settings (R027): read and changed through the chat while she is active, through the character library
 * otherwise. A character who was never active starts from the current settings with her own wake words.
 */
function usePrefs(id: string, name: string, snapshot: Snapshot) {
  const [state, setState] = useTulingState()
  const [error, setError] = useState('')
  const active = (snapshot.characters?.active ?? 'tuling') === id
  const stored = snapshot.characters?.prefs?.[id]
  const base = state?.settings
  const values: Settings | undefined = base && (active ? base : { ...base, wakeWords: wakeWordsFor(id === 'tuling' ? undefined : name, base.wakeWords), wakeCustom: false, ...stored } as Settings)
  async function save(patch: TulingCharacterPrefs) {
    setError('')
    if (!values || !base) return
    if (active) {
      const r = await window.too.tuling({ type: 'configure', settings: { ...base, ...patch } })
      if (r.ok) setState(r.state); else setError(r.error)
    } else {
      try { await window.too.request({ type: 'character.prefs', id, prefs: patch }).then(r => { if (!r.ok) throw Error(r.error) }) }
      catch (e) { setError(e instanceof Error ? e.message : String(e)) }
    }
  }
  return { values, save, error, active, state }
}

/** 角色设置: one character (or 图零零). Her record saves itself a moment after each change; a new one is saved explicitly. */
export function CharacterEditor({ snapshot, request, initial, builtin, initialSection, onClose, onOpenGeneration, onRemake }: { snapshot: Snapshot; request: Request; initial?: Character; builtin?: boolean; initialSection?: CharacterSection; onClose(): void; onOpenGeneration?(projectId: string): void; /** D014: her pictures, persona and voice are changed on the creation results page. */ onRemake?(id: string): void }) {
  const [draft, setDraft] = useState<CharacterDraft>(() => initial ? fromCharacter(initial) : blank())
  const [saved, setSaved] = useState(() => JSON.stringify(initial ? fromCharacter(initial) : blank()))
  const [section, setSection] = useState<CharacterSection>(initialSection ?? (builtin ? 'card' : 'basic'))
  const [busy, setBusy] = useState(''), [error, setError] = useState(''), [leaving, setLeaving] = useState(false), [info, setInfo] = useState('')
  const assets = useMemo(() => new Map(snapshot.assets.map(a => [a.id, a])), [snapshot.assets])
  const isNew = !builtin && !draft.id
  const id = builtin ? 'tuling' : draft.id
  const dirty = !builtin && JSON.stringify(draft) !== saved
  const active = !!id && (snapshot.characters?.active ?? 'tuling') === id
  const patch = (next: Partial<CharacterDraft>) => setDraft(d => ({ ...d, ...next }))
  const valid = !!draft.name.trim() && draft.disclaimerAccepted
  const name = builtin ? '图零零' : draft.name.trim() || initial?.name || '新角色'

  async function save(activate = false): Promise<string | undefined> {
    if (!valid) { setSection('basic'); setError(draft.name.trim() ? '请先勾选下面的使用声明' : '请先填写名字'); return }
    setBusy('save'); setError('')
    const sent = JSON.stringify(draft)
    try {
      const { id } = await request({ type: 'character.save', character: draft }, isNew ? (activate ? `已创建并切换到 ${draft.name}` : `已创建 ${draft.name}`) : undefined) as { id: string }
      const next = { ...draft, id }
      setDraft(d => JSON.stringify(d) === sent ? next : { ...d, id }); setSaved(JSON.stringify(next))
      if (activate && snapshot.characters?.active !== id) await request({ type: 'character.activate', id })
      return id
    } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy('') }
  }
  // Existing characters save a moment after each change (like the settings pages); nothing to remember to press.
  const latest = useRef(save); latest.current = save
  useEffect(() => {
    if (isNew || !dirty || !valid || busy) return
    const t = setTimeout(() => void latest.current(), 700)
    return () => clearTimeout(t)
  }, [draft, isNew, dirty, valid, busy])
  /** AI 创作: needs her saved (the project uses her picture and description). */
  async function generate(purpose: 'idle' | 'action' | 'expression', mood?: CharacterMood, hint?: string) {
    const id = draft.id && !dirty ? draft.id : await save()
    if (!id) return
    setBusy('generate')
    try {
      const r = await request({ type: 'character.generation', id, purpose, ...(mood ? { mood } : {}), ...(hint ? { hint } : {}) }) as CharacterGenerationResult
      if (onOpenGeneration) onOpenGeneration(r.projectId); else setInfo('已在 AI 创作里建好项目，到「AI 创作」页面生成。')
    } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy('') }
  }
  function close() { if (isNew && dirty) setLeaving(true); else onClose() }

  const shownMain = builtin ? mainSections.filter(s => s.id === 'card' || s.id === 'voice' || s.id === 'prefs') : mainSections
  const shownMore = builtin ? [] : moreSections
  const done: Partial<Record<CharacterSection, boolean>> = {
    basic: valid, card: !!draft.card.persona.trim(), voice: !!(draft.voice.referenceAssetId || draft.voice.online),
    looks: !!(draft.portraitAssetId || draft.source.imageAssetId), motion: draft.clips.idle.length > 0, expressions: draft.expressions.some(e => e.clipAssetId || e.voiceAssetId),
  }
  const navButton = (s: { id: CharacterSection; label: string }) => <button key={s.id} className={section === s.id ? 'active' : ''} aria-current={section === s.id ? 'page' : undefined} disabled={isNew && !['basic', 'card', 'voice'].includes(s.id)} onClick={() => setSection(s.id)}>
    <span>{s.label}</span>{done[s.id] ? <Check size={13} aria-label="已填写"/> : <i aria-hidden="true"/>}
  </button>
  return <div className="character-editor">
    <header className="character-editor-head">
      <button className="text-button" onClick={close}><ArrowLeft size={15}/>返回</button>
      <h1>{isNew ? '新建角色' : `${name} · 角色设置`}</h1>
      {active && <span className="character-editor-active"><Check size={12}/>当前角色</span>}
    </header>
    <div className="character-editor-body">
      <nav className="character-editor-nav" aria-label="设置分区">
        {shownMain.map(navButton)}
        {!!shownMore.length && <><small className="character-editor-nav-group">更多</small>{shownMore.map(navButton)}</>}
      </nav>
      <div className="character-editor-content">
        {section === 'basic' && !builtin && <BasicSection draft={draft} patch={patch} assets={assets} all={snapshot.assets} isNew={isNew} request={request} onRemoved={onClose}/>}
        {section === 'card' && (builtin ? <BuiltinCardSection assets={snapshot.assets}/> : <><CardSection draft={draft} patch={patch} request={request}/>{id && <UserCardSection id={id} name={name} snapshot={snapshot}/>}</>)}
        {section === 'voice' && <VoiceSection draft={draft} patch={patch} assets={assets} all={snapshot.assets} request={request} snapshot={snapshot} builtin={builtin}/>}
        {section === 'memory' && id && <MemorySection id={id} name={name} snapshot={snapshot} request={request}/>}
        {section === 'prefs' && id && <PrefsSection id={id} name={name} snapshot={snapshot}/>}
        {section === 'looks' && <LooksSection draft={draft} patch={patch} assets={assets} all={snapshot.assets} snapshot={snapshot} request={request} onSave={() => save()} onRemake={onRemake}/>}
        {section === 'motion' && <MotionSection draft={draft} patch={patch} assets={assets} all={snapshot.assets} generating={busy === 'generate'} onGenerate={generate}/>}
        {section === 'expressions' && <ExpressionSection draft={draft} patch={patch} assets={assets} all={snapshot.assets} generating={busy === 'generate'} onGenerate={generate}/>}
      </div>
    </div>
    <footer className="character-editor-bar">
      <span className={error ? 'error' : ''} role={error ? 'alert' : 'status'}>{error || info || (builtin ? '修改后马上生效' : isNew ? '填好名字并勾选使用声明后即可创建' : busy === 'save' ? '正在保存…' : dirty ? '' : '已保存')}</span>
      {isNew
        ? <><button onClick={close}>取消</button><button disabled={!!busy || !valid} onClick={() => void save(true)}>创建并使用</button><button className="primary" disabled={!!busy || !valid} onClick={() => void save()}>{busy === 'save' ? '正在创建…' : '创建'}</button></>
        : <button className="primary" onClick={onClose}>完成</button>}
    </footer>
    {leaving && <div className="character-editor-leave" role="alertdialog" aria-label="放弃创建">
      <span>还没有创建，确定离开？</span><button onClick={() => setLeaving(false)}>继续填写</button><button className="danger" onClick={onClose}>离开</button>
    </div>}
  </div>
}

type SectionProps = { draft: CharacterDraft; patch(next: Partial<CharacterDraft>): void; assets: Map<string, Asset>; all: Asset[] }

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return <label className="character-field"><span className="character-field-label">{label}{hint && <small>{hint}</small>}</span>{children}</label>
}

function BasicSection({ draft, patch, assets, all, isNew, request, onRemoved }: SectionProps & { isNew: boolean; request: Request; onRemoved(): void }) {
  const [removing, setRemoving] = useState(false), [note, setNote] = useState('')
  return <section className="character-section" aria-label="基本">
    <h2>基本</h2>
    <Field label="名字" hint="最多 20 个字，也是语音聊天时叫醒 TA 的词"><input value={draft.name} maxLength={20} autoFocus={isNew} aria-label="角色名字" onChange={e => patch({ name: e.target.value })}/></Field>
    <Field label="介绍" hint="一两句话写 TA 是谁：身份、性格、和你的关系。AI 写人设时会参考"><textarea rows={4} maxLength={2000} value={draft.source.description} aria-label="角色介绍" onChange={e => patch({ source: { ...draft.source, description: e.target.value } })}/></Field>
    <div className="character-field"><span className="character-field-label">参考图<small>TA 的样子，AI 写人设时会参考</small></span>
      <MediaSlot kind="image" assetId={draft.source.imageAssetId} assets={assets} all={all} label="参考图" onChange={id => patch({ source: { ...draft.source, imageAssetId: id } })}/>
    </div>
    <label className="character-disclaimer"><input type="checkbox" checked={draft.disclaimerAccepted} onChange={e => patch({ disclaimerAccepted: e.target.checked })}/><span><strong>使用声明</strong>{DISCLAIMER}</span></label>
    {!isNew && draft.id && <div className="character-basic-actions">
      <div><strong>导出角色包</strong><small>打包 TA 的人设、服装和素材，可以发给别人导入。角色包可能包含他人作品，请勿公开传播。</small></div>
      <button onClick={() => { setNote(''); void request({ type: 'character.export', id: draft.id! }).then(r => { const x = r as CharacterExportResult; if (!x.cancelled) setNote(`已导出：${x.path}`) }).catch(() => {}) }}><Download size={14}/>导出</button>
      <div><strong>删除角色</strong><small>TA 的服装、聊天记录和记忆会一起删除，素材库里的图片和视频保留。</small></div>
      <button className="danger" onClick={() => setRemoving(true)}><Trash2 size={14}/>删除</button>
      {note && <p className="character-section-note" role="status">{note}</p>}
    </div>}
    {removing && <Modal title="删除角色" className="character-confirm" onClose={() => setRemoving(false)}>
      <div className="character-confirm-body"><p>删除“{draft.name}”？TA 的服装、聊天记录和记忆会一起删除，素材库里的图片和视频保留。</p></div>
      <footer className="modal-actions"><span/><button onClick={() => setRemoving(false)}>取消</button><button className="danger" onClick={() => { setRemoving(false); void request({ type: 'character.remove', id: draft.id! }, `已删除 ${draft.name}`).then(onRemoved).catch(() => {}) }}>删除</button></footer>
    </Modal>}
  </section>
}

/** 图零零: her built-in personality or a template, the user card, her memory and taught actions (one page as before). */
function BuiltinCardSection({ assets }: { assets: Asset[] }) {
  return <section className="character-section" aria-label="人设">
    <h2>人设</h2>
    <p className="character-section-note">图零零的内置性格，也可以选一个模板或自己写。</p>
    <TulingSettings part="persona" assets={assets}/>
  </section>
}

/** How she calls the user and what she knows about them (her own, R027). */
function UserCardSection({ id, name, snapshot }: { id: string; name: string; snapshot: Snapshot }) {
  const { values, save, error } = usePrefs(id, name, snapshot)
  const [userName, setUserName] = useState<string>(), [profile, setProfile] = useState<string>()
  if (!values) return null
  return <section className="character-section" aria-label="关于你">
    <h2>关于你</h2>
    {error && <p className="character-error" role="alert">{error}</p>}
    <Field label="TA 怎么叫你" hint="留空时 TA 不会特别称呼你"><input value={userName ?? values.userName} maxLength={12} aria-label="TA 怎么叫你" onChange={e => setUserName(e.target.value)} onBlur={() => { if (userName !== undefined && userName.trim() !== values.userName) void save({ userName: userName.trim() }) }}/></Field>
    <Field label="说说你自己" hint="你的职业、作息、兴趣，TA 聊天时会记得"><textarea rows={3} maxLength={300} value={profile ?? values.userProfile} aria-label="说说你自己" onChange={e => setProfile(e.target.value)} onBlur={() => { if (profile !== undefined && profile.trim() !== values.userProfile) void save({ userProfile: profile.trim() }) }}/></Field>
  </section>
}

function MemorySection({ id, name, snapshot, request }: { id: string; name: string; snapshot: Snapshot; request: Request }) {
  const { state, active } = usePrefs(id, name, snapshot)
  return <section className="character-section" aria-label="记忆">
    <h2>记忆</h2>
    {active ? state && <MemoryPanel state={state}/> : <div className="character-memory-other">
      <span>切换到{name}后可以查看和修改 TA 的记忆。</span>
      <button onClick={() => void request({ type: 'character.activate', id }, `已切换到 ${name}`).catch(() => {})}>切换到{name}</button>
    </div>}
  </section>
}

const permissionCopy: Record<Settings['permission'], { name: string; hint: string }> = {
  chat: { name: '只聊天', hint: '只陪你聊天，不碰电脑。' },
  confirm: { name: '每次先问我', hint: '换壁纸、开游戏、整理文件前先问你。' },
  full: { name: '放手做', hint: '按你的话直接去做，不再询问。' },
}

/** TA 能做多少事: permission, wake words, speaking and greetings — hers alone (R027). */
function PrefsSection({ id, name, snapshot }: { id: string; name: string; snapshot: Snapshot }) {
  const { values, save, error, state } = usePrefs(id, name, snapshot)
  const [word, setWord] = useState(''), [askFull, setAskFull] = useState(false), [notice, setNotice] = useState('')
  if (!values) return <section className="character-section"><p className="character-section-note">正在读取设置…</p></section>
  const local = state?.settings.mode === 'local'
  function addWord() {
    const value = word.trim()
    if (!/^\p{Script=Han}{2,8}$/u.test(value)) { setNotice('叫醒 TA 的词要 2 到 8 个汉字'); return }
    if (values!.wakeWords.includes(value) || values!.wakeWords.length >= 8) return
    setWord(''); setNotice(''); void save({ wakeWords: [...values!.wakeWords, value], wakeCustom: true })
  }
  return <section className="character-section character-prefs" aria-label="TA 能做多少事">
    <h2>TA 能做多少事</h2>
    {(error || notice) && <p className="character-error" role="alert">{error || notice}</p>}
    <div className="character-field"><span className="character-field-label">TA 能做多少事<small>让 TA 帮你操作电脑时，要不要先问你</small></span>
      <div className="tuling-personas">{(['chat', 'confirm', 'full'] as const).map(p => <button key={p} className={values.permission === p ? 'selected' : ''} aria-pressed={values.permission === p} disabled={local && p !== 'chat'}
        onClick={() => p === 'full' && values.permission !== 'full' ? setAskFull(true) : void save({ permission: p })}><strong>{permissionCopy[p].name}{p === 'confirm' ? '（推荐）' : ''}</strong><small>{permissionCopy[p].hint}</small></button>)}</div>
      {local && <small className="character-field-note">本地运行只能聊天。要让 TA 操作电脑，请在 设置 → 运行方式 改用自定义在线。</small>}
      {askFull && <FullPermissionDialog name={name} onCancel={() => setAskFull(false)} onConfirm={() => { setAskFull(false); void save({ permission: 'full' }) }}/>}
    </div>
    <div className="character-field"><span className="character-field-label">叫醒 TA 的词<small>语音聊天时说这个词，TA 才开始听</small></span>
      <div className="tuling-words">{values.wakeWords.map(w => <span key={w}>{w}{values.wakeWords.length > 1 && <button className="icon-button" aria-label={'删除 ' + w} onClick={() => void save({ wakeWords: values.wakeWords.filter(x => x !== w), wakeCustom: true })}><X size={12}/></button>}</span>)}
        {values.wakeWords.length < 8 && <form onSubmit={e => { e.preventDefault(); addWord() }}><input value={word} maxLength={8} placeholder="再加一个" aria-label="新的叫醒 TA 的词" onChange={e => setWord(e.target.value)}/><button type="submit" disabled={!word.trim()}>添加</button></form>}
        {values.wakeCustom && id !== 'tuling' && <button className="text-button" onClick={() => void save({ wakeWords: wakeWordsFor(name, values.wakeWords), wakeCustom: false })}>改回 TA 的名字</button>}
      </div>
    </div>
    <label className="settings-row"><span>需要先叫醒 TA<small>关掉后，语音聊天时 TA 一直在听</small></span><input type="checkbox" checked={values.useWake} onChange={e => void save({ useWake: e.target.checked })}/></label>
    <label className="settings-row"><span>说出回复<small>关掉后 TA 只打字，不说话</small></span><input type="checkbox" checked={values.speak} onChange={e => void save({ speak: e.target.checked })}/></label>
    <label className="settings-row"><span>主动打招呼<small>很久没聊时 TA 会先开口，每天最多两次</small></span><input type="checkbox" checked={values.greetings} onChange={e => void save({ greetings: e.target.checked })}/></label>
  </section>
}

/** autoWrite (创建角色): also a 「按介绍写」 button that writes from her name, intro and picture alone. */
export function CardSection({ draft, patch, request, autoWrite }: { draft: CharacterDraft; patch(next: Partial<CharacterDraft>): void; request: Request; autoWrite?: boolean }) {
  const [auto, setAuto] = useState(false), [autoError, setAutoError] = useState('')
  const [undo, setUndo] = useState<CharacterDraft['card']>()
  const card = draft.card, setCard = (next: Partial<CharacterDraft['card']>) => patch({ card: { ...card, ...next } })
  /** R039: what the user wants, in plain words, plus her name, intro and picture → persona, greeting and examples. */
  async function write(need: string) {
    const description = [draft.source.description.trim(), need ? `想要的样子：${need}` : ''].filter(Boolean).join('\n').slice(0, 2000)
    // The error shows next to the box (with 去设置), not as a second notice.
    const reply = await window.too.request({ type: 'character.draft', name: draft.name.trim() || 'TA', description, ...(draft.source.imageAssetId ? { imageAssetId: draft.source.imageAssetId } : {}) })
    if (!reply.ok) throw new Error(reply.error)
    const r = reply.data as CharacterDraftCard
    setUndo(card); patch({ card: { persona: r.persona, greeting: r.greeting || card.greeting, examples: r.examples.length ? r.examples : card.examples } })
  }
  return <section className="character-section" aria-label="人设">
    <div className="character-section-head"><h2>人设</h2>
      <div className="character-section-tools">
        <Select aria-label="从模板开始" value="" onChange={e => { if (!e.target.value) return; setUndo(card); setCard({ persona: personaText(e.target.value).replace(/图零零/g, draft.name.trim() || 'TA') }) }}>
          <option value="">从模板开始…</option>{tulingPersonas.filter(p => p.id !== 'custom').map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
        </Select>
      </div>
    </div>
    {autoWrite && <div className="character-auto-write">
      <button className="primary" disabled={auto || !(draft.source.description.trim() || draft.source.imageAssetId)} title={draft.source.description.trim() || draft.source.imageAssetId ? undefined : '先在上一步写介绍或上传参考图'}
        onClick={() => { setAuto(true); setAutoError(''); void write('').catch(e => setAutoError(e instanceof Error ? e.message : String(e))).finally(() => setAuto(false)) }}><Sparkles size={14}/>{auto ? '正在写…' : '按介绍让 AI 写'}</button>
      <small>根据名字、介绍{draft.source.imageAssetId ? '和参考图' : ''}写出设定、开场白和示例对话</small>
      {undo && !auto && <button className="text-button" onClick={() => { patch({ card: undo }); setUndo(undefined) }}><Undo2 size={13}/>撤销</button>}
      {autoError && <p className="character-error" role="alert">{autoError}</p>}
    </div>}
    <AiAssist placeholder={autoWrite ? '或者说说你想要什么样的 TA，比如：嘴硬心软，说话爱带「哼」' : '说说你想要什么样的 TA，比如：一只傲娇的猫娘学姐'} onWrite={write} onUndo={() => { if (undo) { patch({ card: undo }); setUndo(undefined) } }}/>
    <Field label="人设" hint="TA 是谁、什么性格、怎么说话。用「你是……」来写"><textarea rows={10} maxLength={4000} value={card.persona} aria-label="角色设定" onChange={e => setCard({ persona: e.target.value })}/></Field>
    <Field label="开场白" hint="第一次聊天时 TA 先说的话"><input value={card.greeting} maxLength={300} aria-label="开场白" onChange={e => setCard({ greeting: e.target.value })}/></Field>
    <div className="character-field"><span className="character-field-label">示例对话<small>写一两组「你说 / TA 回」，最能让 TA 学会说话的语气</small></span>
      <div className="character-examples">
        {card.examples.map((ex, i) => <div className="character-example" key={i}>
          <input value={ex.user} maxLength={200} placeholder="用户" aria-label={`示例 ${i + 1} 用户`} onChange={e => setCard({ examples: card.examples.map((x, j) => j === i ? { ...x, user: e.target.value } : x) })}/>
          <input value={ex.reply} maxLength={400} placeholder="角色" aria-label={`示例 ${i + 1} 角色`} onChange={e => setCard({ examples: card.examples.map((x, j) => j === i ? { ...x, reply: e.target.value } : x) })}/>
          <button className="icon-button" aria-label={`删除示例 ${i + 1}`} onClick={() => setCard({ examples: card.examples.filter((_, j) => j !== i) })}><X size={14}/></button>
        </div>)}
        {card.examples.length < 4 && <button className="text-button" onClick={() => setCard({ examples: [...card.examples, { user: '', reply: '' }] })}><Plus size={13}/>添加示例</button>}
      </div>
    </div>
  </section>
}

function LooksSection({ draft, assets, snapshot, request, onSave, onRemake }: SectionProps & { snapshot: Snapshot; request: Request; onSave(): Promise<string | undefined>; onRemake?(id: string): void }) {
  const [outfitDialog, setOutfitDialog] = useState<'new' | string>()
  const outfits = draft.id ? snapshot.desktop.customOutfits.filter(o => o.characterId === draft.id) : []
  return <section className="character-section" aria-label="立绘和服装">
    <h2>立绘和服装</h2>
    <div className="character-field character-remake"><span className="character-field-label">全身图</span>
      <span className="character-remake-art">{draft.portraitAssetId && assets.get(draft.portraitAssetId) ? <img src={assets.get(draft.portraitAssetId)!.url} alt=""/> : <ImagePlus size={20}/>}</span>
      {draft.id && onRemake && <button onClick={() => onRemake(draft.id!)}><RefreshCw size={14}/>调整或重新生成</button>}
    </div>
    <div className="character-field"><span className="character-field-label">服装<small>在主页衣橱里显示；每套的桌面视频和聊天待机在「本套内容」里设置</small></span>
      <div className="character-outfits">
        {outfits.map(o => { const a = assets.get(o.assetId); const dailies = snapshot.desktop.outfitAssignments.filter(x => x.outfitId === o.id).length
          return <button key={o.id} className="character-outfit" onClick={() => setOutfitDialog(o.id)}>
            <span className="character-outfit-art">{a ? <img src={a.url} alt=""/> : <ImagePlus size={20}/>}</span><strong>{o.name}</strong><small>{dailies} 段日常</small>
          </button> })}
        <button className="character-outfit add" onClick={() => { if (draft.id) setOutfitDialog('new'); else void onSave().then(id => { if (id) setOutfitDialog('new') }) }}><Plus size={18}/><strong>添加服装</strong></button>
      </div>
    </div>
    {outfitDialog && <CustomOutfitDialog snapshot={snapshot} request={request} characterId={draft.id} editing={outfitDialog === 'new' ? undefined : characterOutfits.find(o => o.id === outfitDialog)} onClose={() => setOutfitDialog(undefined)}/>}
  </section>
}

type GenerateProps = { generating: boolean; onGenerate(purpose: 'idle' | 'action' | 'expression', mood?: CharacterMood, hint?: string): void }
function MotionSection({ draft, patch, assets, all, generating, onGenerate }: SectionProps & GenerateProps) {
  const [hint, setHint] = useState('')
  const clips = draft.clips
  return <section className="character-section" aria-label="动作视频">
    <h2>动作视频</h2>
    <p className="character-section-note">待机视频现在跟着服装走，在主页「本套内容 → 聊天形象」里设置；这里的待机是所有服装通用的。</p>
    <div className="character-field"><span className="character-field-label">通用待机<small>服装没有自己的待机视频时播放</small></span>
      <div className="character-videos">
        {clips.idle.map(id => <VideoTile key={id} asset={assets.get(id)} onRemove={() => patch({ clips: { ...clips, idle: clips.idle.filter(x => x !== id) } })}/>)}
        <div className="character-video-add">
          <button disabled={generating} onClick={() => onGenerate('idle')}><Sparkles size={14}/>AI 生成</button>
        </div>
      </div>
    </div>
    <div className="character-field"><span className="character-field-label">动作<small>聊天时提到动作名字（比如「挥手」）TA 就会做</small></span>
      <div className="character-actions-list">
        {clips.actions.map((a, i) => <div className="character-action-row" key={a.assetId}>
          <VideoTile asset={assets.get(a.assetId)} compact/>
          <input value={a.label} maxLength={12} aria-label="动作名称" onChange={e => patch({ clips: { ...clips, actions: clips.actions.map((x, j) => j === i ? { ...x, label: e.target.value } : x) } })}/>
          <button className="icon-button" aria-label={`删除动作 ${a.label}`} onClick={() => patch({ clips: { ...clips, actions: clips.actions.filter((_, j) => j !== i) } })}><Trash2 size={14}/></button>
        </div>)}
        <div className="character-video-add">
          <input value={hint} maxLength={40} placeholder="说说想让 TA 做什么动作，比如：挥手打招呼" aria-label="想让 TA 做的动作" onChange={e => setHint(e.target.value)}/>
          <button disabled={generating || !hint.trim()} onClick={() => onGenerate('action', undefined, hint.trim())}><Sparkles size={14}/>AI 生成</button>
        </div>
      </div>
    </div>
  </section>
}

function ExpressionSection({ draft, patch, assets, all, generating, onGenerate }: SectionProps & GenerateProps) {
  const set = (mood: CharacterMood, next: { clipAssetId?: string; voiceAssetId?: string }) => {
    const current = draft.expressions.find(e => e.mood === mood) ?? { mood }
    const merged = { ...current, ...next }
    const others = draft.expressions.filter(e => e.mood !== mood)
    patch({ expressions: merged.clipAssetId || merged.voiceAssetId ? [...others, merged].sort((a, b) => characterMoods.indexOf(a.mood) - characterMoods.indexOf(b.mood)) : others })
  }
  return <section className="character-section" aria-label="表情">
    <h2>表情</h2>
    <p className="character-section-note">TA 说的每句话带着情绪时，播对应的表情视频、用对应的录音说。不设也能正常聊天。</p>
    <div className="character-expressions">
      {characterMoods.map(mood => { const e = draft.expressions.find(x => x.mood === mood)
        return <div className="character-expression" key={mood}>
          <strong>{characterMoodNames[mood]}</strong>
          <MediaSlot compact kind="video" generatedOnly assetId={e?.clipAssetId} assets={assets} all={all} label={`${characterMoodNames[mood]}视频`} onChange={id => set(mood, { clipAssetId: id })}
            action={<button className="icon-button" title="AI 生成" aria-label={`AI 生成${characterMoodNames[mood]}视频`} disabled={generating} onClick={() => onGenerate('expression', mood)}><Sparkles size={14}/></button>}/>
          <MediaSlot compact kind="audio" assetId={e?.voiceAssetId} assets={assets} all={all} label={`${characterMoodNames[mood]}录音`} onChange={id => set(mood, { voiceAssetId: id })}/>
        </div> })}
    </div>
  </section>
}

/**
 * 声音 (R027, user 11-21: 「怎么设置专属音色呢」): TA's voice from a recording — uploaded in any common audio format or
 * recorded here — and a sentence in it. Copy follows the current way.
 */
function VoiceSection({ draft, patch, assets, request, snapshot, builtin }: SectionProps & { request: Request; snapshot: Snapshot; builtin?: boolean }) {
  const [state, setState] = useTulingState()
  const [consent, setConsent] = useState(false), [busy, setBusy] = useState(''), [error, setError] = useState(''), [info, setInfo] = useState('')
  const [recording, setRecording] = useState(false)
  const file = useRef<HTMLInputElement>(null), player = useRef<HTMLAudioElement | undefined>(undefined)
  useEffect(() => () => player.current?.pause(), [])
  const id = builtin ? 'tuling' : draft.id
  const active = !!id && (snapshot.characters?.active ?? 'tuling') === id
  const asset = draft.voice.referenceAssetId ? assets.get(draft.voice.referenceAssetId) : undefined
  const mode = state?.settings.mode
  const name = builtin ? '图零零' : draft.name.trim() || 'TA'
  function play(url: string) { player.current?.pause(); player.current = new Audio(url); void player.current.play().catch(() => setError('没能播放，请检查系统音量和输出设备。')) }
  async function save(data: ArrayBuffer, fileName: string) {
    if (!draft.id) return
    setBusy('save'); setError(''); setInfo('')
    try {
      const voice = await toVoiceWav(data)
      URL.revokeObjectURL(voice.url)
      const r = await request({ type: 'character.voice.save', id: draft.id, wav: voice.base64, name: fileName, consent: true }) as { assetId: string; seconds: number }
      patch({ voice: { ...draft.voice, referenceAssetId: r.assetId } })
      setInfo(voice.trimmed ? `录音超过 ${VOICE_MAX_SECONDS} 秒，已保留前 25 秒。` : `已保存 ${r.seconds.toFixed(1)} 秒的录音。`)
    } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy('') }
  }
  async function speak() {
    setBusy('speak'); setError('')
    const r = await window.too.tuling({ type: 'voice-test', which: 'tts' })
    setBusy('')
    if (!r.ok) { setError(r.error); return }
    setState(r.state)
    if (r.speechUrl) play(r.speechUrl)
  }
  const wayNote = mode === 'online' ? `「自定义在线」时${name}用你的语音服务的音色（下面「在线音色」）；改用本地时用这段录音。`
    : `在这台电脑上克隆${name}的声音，录音不会上传。`
  const status = !active ? `切换到${name}后可以试听。` : ''
  if (builtin) return <section className="character-section" aria-label="声音">
    <h2>声音</h2>
    <p className="character-section-note">图零零用本地语音合成说话（开源版不带她的原声录音；把参考录音放到 resources/voice/reference.wav 即可用它克隆）。</p>
    {status && <p className="character-voice-status" role="status">{status}</p>}
    {active && <div className="character-voice-actions"><button className="primary" disabled={!!busy} onClick={() => void speak()}><Play size={14}/>{busy === 'speak' ? '正在生成…' : '图零零用这个声音说一句'}</button></div>}
    {error && <p className="character-error" role="alert">{error}</p>}
  </section>
  return <section className="character-section" aria-label="声音">
    <h2>声音</h2>
    <p className="character-section-note">上传或录一段{name}的声音，{name}就会用这个声音说话；不设时用默认声音。{wayNote}</p>
    {!draft.id ? <p className="character-section-note">先创建角色，再设置声音。</p> : <>
      <div className="character-field"><span className="character-field-label">{name}的录音<small>5–30 秒、只有一个人在说话、没有背景音乐。MP3、M4A、WAV、FLAC 等常见格式都可以，视频文件里的声音也行</small></span>
        {asset ? <div className="character-media audio">
          <span className="character-media-preview"><button className="icon-button" aria-label="试听原录音" onClick={() => play(asset.url)}><Play size={15}/></button></span>
          <span className="character-media-name">{friendlyAssetName(asset)}{asset.durationMs ? <small>{(asset.durationMs / 1000).toFixed(1)} 秒 · 原录音</small> : null}</span>
          <span className="character-media-actions"><button className="icon-button" aria-label="不用这段录音" title="不用这段录音" onClick={() => patch({ voice: { ...draft.voice, referenceAssetId: undefined } })}><X size={14}/></button></span>
        </div> : draft.voice.referenceAssetId ? <p className="character-section-note">原来的录音已不在素材库，请重新上传或录一段。</p> : null}
      </div>
      <label className="character-disclaimer"><input type="checkbox" checked={consent} onChange={e => setConsent(e.target.checked)}/><span><strong>声音授权</strong>这是我本人的声音，或已取得声音主人的同意。</span></label>
      <div className="character-voice-actions">
        <button disabled={!consent || !!busy} onClick={() => file.current?.click()}><Upload size={14}/>{busy === 'save' ? '正在处理…' : asset ? '换一段录音' : '上传录音'}</button>
        <button disabled={!consent || !!busy} onClick={() => setRecording(true)}><Mic size={14}/>在这里录一段</button>
        <input ref={file} type="file" hidden accept="audio/*,video/*,.mp3,.m4a,.aac,.wav,.flac,.ogg,.oga,.opus,.webm,.wma,.amr,.mp4,.mov" onChange={e => { const f = e.target.files?.[0]; e.target.value = ''; if (f) void f.arrayBuffer().then(buffer => save(buffer, f.name)) }}/>
      </div>
      {(error || info) && <p className={error ? 'character-error' : 'character-section-note'} role={error ? 'alert' : 'status'}>{error || info}</p>}
      {asset && <>
        {status && <p className="character-voice-status" role="status">{status}</p>}
        {active && <div className="character-voice-actions"><button className="primary" disabled={!!busy} onClick={() => void speak()}><Play size={14}/>{busy === 'speak' ? '正在生成…' : `${name}用这个声音说一句`}</button></div>}
      </>}
      <details className="character-voice-more"><summary>自定义在线的音色</summary>
        <Field label="在线音色" hint="只在「自定义在线」时用：填你的语音服务商给的音色名，不懂可以不填"><input value={draft.voice.online ?? ''} maxLength={200} aria-label="在线音色" onChange={e => patch({ voice: { ...draft.voice, online: e.target.value || undefined } })}/></Field>
      </details>
    </>}
    {recording && <VoiceRecordDialog name={name} onClose={() => setRecording(false)} onDone={buffer => { setRecording(false); void save(buffer, `${name}的录音.wav`) }}/>}
  </section>
}

/** 在这里录一段: read the lines aloud; the microphone is on only while recording. */
export function VoiceRecordDialog({ name, onClose, onDone }: { name: string; onClose(): void; onDone(data: ArrayBuffer): void }) {
  const recorder = useRef(new VoiceRecorder())
  const [phase, setPhase] = useState<'ready' | 'recording'>('ready'), [seconds, setSeconds] = useState(0), [error, setError] = useState('')
  useEffect(() => () => recorder.current.release(), [])
  useEffect(() => { if (phase !== 'recording') return; const t = setInterval(() => setSeconds(s => s + 1), 1000); return () => clearInterval(t) }, [phase])
  async function start() {
    setError('')
    try { await recorder.current.start(() => void stop()); setSeconds(0); setPhase('recording') }
    catch { setError('打不开麦克风。请在 设置 → 语音与设备 里检查麦克风，或改为上传录音。') }
  }
  async function stop() { const data = await recorder.current.stop(); setPhase('ready'); if (data) onDone(data) }
  return <Modal title={`录一段${name}的声音`} className="character-voice-record" onClose={() => { recorder.current.release(); onClose() }}>
    <div className="character-voice-record-body">
      <p>找一个安静的地方，用平常说话的语气，把下面这段读一遍（大约 15 秒）：</p>
      <blockquote>{voiceScript}</blockquote>
      <p className="character-voice-record-time" aria-live="polite">{phase === 'recording' ? `正在录音 ${seconds} 秒（最长 ${VOICE_MAX_SECONDS} 秒）` : '准备好了就点「开始录音」。'}</p>
      {error && <p className="character-error" role="alert">{error}</p>}
    </div>
    <footer className="modal-actions"><span/>
      <button onClick={() => { recorder.current.release(); onClose() }}>取消</button>
      {phase === 'ready' ? <button className="primary" onClick={() => void start()}><Mic size={14}/>开始录音</button> : <button className="primary" onClick={() => void stop()}><Square size={14}/>录好了</button>}
    </footer>
  </Modal>
}

// ---------- media ----------
function VideoTile({ asset, onRemove, compact }: { asset?: Asset; onRemove?(): void; compact?: boolean }) {
  return <div className={`character-video ${compact ? 'compact' : ''}`}>
    {asset ? <img src={asset.thumbnail} alt=""/> : <span className="character-video-missing">已移除</span>}
    {asset && !compact && <small>{((asset.durationMs ?? 0) / 1000).toFixed(1)} 秒</small>}
    {onRemove && <button className="icon-button" aria-label="移除" onClick={onRemove}><X size={13}/></button>}
  </div>
}

/** One picture / video / recording: preview, choose from the library (or import), remove. */
function MediaSlot({ kind, assetId, assets, all, label, onChange, action, compact, generatedOnly }: { kind: Asset['kind']; assetId?: string; assets: Map<string, Asset>; all: Asset[]; label: string; onChange(id?: string): void; action?: ReactNode; compact?: boolean; /** D014: filled by AI only (its 生成 button is the action); nothing is picked by hand. */ generatedOnly?: boolean }) {
  const [picking, setPicking] = useState(false), [playing, setPlaying] = useState(false)
  const audio = useRef<HTMLAudioElement | undefined>(undefined)
  const asset = assetId ? assets.get(assetId) : undefined
  useEffect(() => () => audio.current?.pause(), [])
  function toggle() {
    if (!asset) return
    if (playing) { audio.current?.pause(); setPlaying(false); return }
    audio.current?.pause(); audio.current = new Audio(asset.url); audio.current.onended = () => setPlaying(false)
    void audio.current.play().then(() => setPlaying(true)).catch(() => setPlaying(false))
  }
  return <div className={`character-media ${kind} ${compact ? 'compact' : ''}`}>
    <span className="character-media-preview">
      {asset ? kind === 'audio' ? <button className="icon-button" aria-label={playing ? '停止' : '试听'} onClick={toggle}>{playing ? <Pause size={15}/> : <Play size={15}/>}</button> : <img src={kind === 'image' ? asset.url : asset.thumbnail} alt=""/>
        : kind === 'audio' ? <AudioLines size={18}/> : <ImagePlus size={18}/>}
    </span>
    <span className="character-media-name">{asset ? <>{friendlyAssetName(asset)}{asset.durationMs ? <small>{(asset.durationMs / 1000).toFixed(1)} 秒</small> : null}</> : assetId ? <small>素材已移除</small> : <small>未设置</small>}</span>
    <span className="character-media-actions">
      {action}
      {!generatedOnly && <button className={compact ? 'icon-button' : ''} aria-label={`${asset ? '更换' : '选择'}${label}`} title={asset ? '更换' : '选择'} onClick={() => setPicking(true)}>{compact ? <Plus size={14}/> : asset ? '更换' : '选择'}</button>}
      {assetId && <button className="icon-button" aria-label={`移除${label}`} title="移除" onClick={() => onChange(undefined)}><X size={14}/></button>}
    </span>
    {picking && <AssetPicker title={`选择${label}`} confirm="选择" kinds={[kind]} assets={all} onClose={() => setPicking(false)} onPick={([c]) => { onChange(c.asset.id); setPicking(false) }}/>}
  </div>
}
