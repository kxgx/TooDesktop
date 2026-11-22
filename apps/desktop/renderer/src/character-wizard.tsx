import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ArrowLeft, Check, ImagePlus, Loader2, Play, RefreshCw, Sparkles, X } from 'lucide-react'
import type { Character, CharacterDraft, CharacterDraftCard, CharacterImageKind, CharacterImageResult } from '../../../../packages/contracts/characters.ts'
import type { Command, Snapshot } from '../../../../packages/contracts/index.ts'
import type { TulingState } from '../../../../packages/contracts/tuling.ts'
import { AssetPicker } from './asset-picker.tsx'
import { DISCLAIMER } from './character-editor.tsx'
import './character-wizard.css'

/**
 * 创建角色: one page the user fills — name, description and an optional reference picture — then one button. Everything
 * else is made without asking: persona, turnaround, full-body picture and avatar. The results page lets each item be
 * changed or made again. Pictures are drawn by the local picture model; her voice is a recording added in the editor.
 */
type Request = (command: Command, message?: string) => Promise<unknown>
type ItemId = 'card' | 'turnaround' | 'cover' | 'avatar'
type Item = { state: 'wait' | 'run' | 'done' | 'error' | 'skip'; error?: string }
const blank = (): CharacterDraft => ({ name: '', source: { description: '' }, card: { persona: '', greeting: '', examples: [] }, clips: { idle: [], actions: [] }, expressions: [], voice: {}, disclaimerAccepted: false, status: 'draft' })
const fromCharacter = ({ createdAt: _created, ...c }: Character): CharacterDraft => structuredClone(c)
const message = (e: unknown) => e instanceof Error ? e.message : String(e)
const newer = (next: TulingState) => (prev: TulingState | undefined) => !prev || next.rev >= prev.rev ? next : prev
async function call<T>(command: Command): Promise<T> {
  const r = await window.too.request(command)
  if (!r.ok) throw Error(r.error)
  return r.data as T
}
function useTuling() {
  const [state, setState] = useState<TulingState>()
  useEffect(() => {
    void window.too.tuling({ type: 'state' }).then(r => { if (r.ok) setState(newer(r.state)) })
    return window.too.subscribe(e => { if (e.type === 'tuling') setState(newer(e.state)) })
  }, [])
  return [state, (next: TulingState) => setState(newer(next))] as const
}

export function CharacterWizard({ snapshot, request, continueId, embedded, onClose, onFinished }: {
  snapshot: Snapshot; request: Request; continueId?: string; embedded?: boolean
  onClose(): void
  onFinished?(id: string, chat: boolean): void
}) {
  const initial = continueId ? snapshot.characters?.characters.find(c => c.id === continueId) : undefined
  const [draft, setDraft] = useState<CharacterDraft>(() => initial ? fromCharacter(initial) : blank())
  const [page, setPage] = useState<'form' | 'result'>(initial ? 'result' : 'form')
  const [appearance, setAppearance] = useState('')
  const [items, setItems] = useState<Partial<Record<ItemId, Item>>>({})
  const [busy, setBusy] = useState(false), [error, setError] = useState('')
  const [state] = useTuling()
  const stored = draft.id ? snapshot.characters?.characters.find(c => c.id === draft.id) : undefined
  // Pictures and voices are set by the library: take them from the record, keep what is typed here.
  useEffect(() => {
    if (!stored) return
    setDraft(d => ({ ...d, portraitAssetId: stored.portraitAssetId, avatarAssetId: stored.avatarAssetId, turnaroundAssetId: stored.turnaroundAssetId, voice: { ...d.voice, referenceAssetId: stored.voice.referenceAssetId } }))
  }, [stored?.portraitAssetId, stored?.avatarAssetId, stored?.turnaroundAssetId, stored?.voice.referenceAssetId]) // eslint-disable-line react-hooks/exhaustive-deps
  // The steps run across renders: keep the newest pictures (set by the library) even when a render brings an older draft,
  // so a later save never clears a turnaround or picture made a moment ago.
  const latest = useRef(draft)
  latest.current = { ...draft, turnaroundAssetId: draft.turnaroundAssetId ?? latest.current.turnaroundAssetId, portraitAssetId: draft.portraitAssetId ?? latest.current.portraitAssetId, avatarAssetId: draft.avatarAssetId ?? latest.current.avatarAssetId, voice: { ...draft.voice, referenceAssetId: draft.voice.referenceAssetId ?? latest.current.voice.referenceAssetId } }
  const patch = (next: Partial<CharacterDraft>) => setDraft(d => ({ ...d, ...next }))

  async function save(status: 'draft' | 'ready' = latest.current.status === 'ready' ? 'ready' : 'draft'): Promise<string> {
    const next = { ...latest.current, status, ...(stored?.turnaroundAssetId && !latest.current.turnaroundAssetId ? { turnaroundAssetId: stored.turnaroundAssetId } : {}), ...(stored?.portraitAssetId && !latest.current.portraitAssetId ? { portraitAssetId: stored.portraitAssetId } : {}), ...(stored?.avatarAssetId && !latest.current.avatarAssetId ? { avatarAssetId: stored.avatarAssetId } : {}) }
    const { id } = await request({ type: 'character.save', character: next }) as { id: string }
    latest.current = { ...next, id }; setDraft(latest.current)
    return id
  }
  const mark = (id: ItemId, item: Item) => setItems(x => ({ ...x, [id]: item }))
  /** Run one item; an error stays on that item (with 重试) and the rest carries on. */
  async function step(id: ItemId, work: () => Promise<void>) {
    mark(id, { state: 'run' })
    try { await work(); mark(id, { state: 'done' }); return true }
    catch (e) { mark(id, { state: 'error', error: message(e) }); return false }
  }
  async function ensureAppearance() {
    if (appearance.trim()) return appearance
    const d = latest.current
    const text = (await call<{ text: string }>({ type: 'character.appearance', name: d.name.trim(), intro: d.source.description.trim().slice(0, 2000), ...(d.card.persona.trim() ? { persona: d.card.persona.trim().slice(0, 4000) } : {}) })).text
    setAppearance(text)
    return text
  }
  async function makeImage(kind: 'turnaround' | 'cover' | 'avatar', id: string) {
    const look = kind === 'turnaround' || !latest.current.turnaroundAssetId ? await ensureAppearance() : appearance
    const { assetId } = await call<CharacterImageResult>({ type: 'character.image', id, kind, appearance: look.trim().slice(0, 1000) })
    await call({ type: 'character.image.use', id, kind, assetId })
    latest.current = { ...latest.current, ...(kind === 'turnaround' ? { turnaroundAssetId: assetId } : kind === 'avatar' ? { avatarAssetId: assetId } : { portraitAssetId: assetId }) }
    setDraft(latest.current)
  }
  const actions: Record<ItemId, (id: string) => Promise<void>> = {
    card: async () => {
      const d = latest.current
      const r = await call<CharacterDraftCard>({ type: 'character.draft', name: d.name.trim(), description: d.source.description.trim().slice(0, 2000), ...(d.source.imageAssetId ? { imageAssetId: d.source.imageAssetId } : {}) })
      latest.current = { ...d, card: { persona: r.persona, greeting: r.greeting || d.card.greeting, examples: r.examples.length ? r.examples : d.card.examples } }
      setDraft(latest.current); await save()
    },
    turnaround: id => makeImage('turnaround', id),
    cover: id => makeImage('cover', id),
    // User 11-22: 「头像也需要单独生成」: a head-and-shoulders picture drawn from her full-body picture.
    avatar: id => makeImage('avatar', id),
  }
  /** 开始生成: save, then every item in order without asking (images need the persona's look; the cover needs the turnaround). */
  async function start() {
    if (!draft.name.trim()) return setError('先填名字')
    if (!draft.disclaimerAccepted) return setError('先勾选使用声明')
    setBusy(true); setError('')
    try {
      const id = await save()
      setPage('result')
      setItems({ card: { state: 'wait' }, turnaround: { state: 'wait' }, cover: { state: 'wait' }, avatar: { state: 'wait' } })
      await step('card', () => actions.card(id))
      const sheet = await step('turnaround', () => actions.turnaround(id))
      const body = sheet && await step('cover', () => actions.cover(id))
      if (!sheet) mark('cover', { state: 'error', error: '三视图没做好，先重做三视图' })
      if (body) await step('avatar', () => actions.avatar(id)); else mark('avatar', { state: 'error', error: '全身图没做好，先重做全身图' })
    } catch (e) { setError(message(e)) } finally { setBusy(false) }
  }
  const again = (item: ItemId) => { if (draft.id) { setBusy(true); void step(item, () => actions[item](draft.id!)).finally(() => setBusy(false)) } }
  const finish = () => { setBusy(true); setError(''); void (async () => {
    try {
      const id = await save('ready')
      await request({ type: 'character.activate', id }, `已切换到 ${draft.name.trim()}`)
      onFinished?.(id, !embedded); onClose()
    } catch (e) { setError(message(e)) } finally { setBusy(false) }
  })() }
  const later = () => { if (draft.name.trim() && draft.disclaimerAccepted) void save().then(onClose, onClose); else onClose() }
  const running = Object.values(items).some(i => i?.state === 'run' || i?.state === 'wait')
  // R060: 本地 draws with the local picture model; when it is not ready, its one-line reason sits by the buttons that draw.
  const local = state?.settings.mode === 'local' && state.localImage && !state.localImage.ready ? state.localImage : undefined
  const download = () => { later(); window.dispatchEvent(new CustomEvent('too:open-settings', { detail: 'models' })) }
  const localNote = local && <span className="wizard-way-note">{local.note}{local.canDownload && <button className="text-button" onClick={download}>下载</button>}</span>

  return <div className={`character-wizard ${embedded ? 'embedded' : ''}`} data-tour="create-character" role={embedded ? undefined : 'dialog'} aria-modal={embedded ? undefined : true} aria-label="创建角色">
    {!embedded && <header className="character-wizard-head"><button className="text-button" onClick={later}><ArrowLeft size={15}/>返回</button><h1>{page === 'form' ? '创建角色' : draft.name.trim() || '新角色'}</h1></header>}
    <main className="character-wizard-body">
      {page === 'form'
        ? <FormPage draft={draft} patch={patch} snapshot={snapshot}/>
        : <ResultPage draft={draft} patch={patch} snapshot={snapshot} items={items} busy={busy} appearance={appearance} setAppearance={setAppearance} again={again} onSaveCard={() => void save()}/>}
      {error && <p className="character-error wizard-error" role="alert">{error}</p>}
    </main>
    <footer className="character-wizard-foot">
      <button className="text-button" disabled={busy && page === 'form'} onClick={later}>以后再说</button>
      <div>
        {localNote}
        {page === 'form'
          ? <button className="primary" disabled={busy || !draft.name.trim() || !draft.disclaimerAccepted} onClick={() => void start()}>{busy ? <Loader2 size={14} className="spin"/> : <Sparkles size={14}/>}开始生成</button>
          : <>
            <button className="primary" disabled={busy || running} onClick={finish}><Check size={14}/>完成</button>
          </>}
      </div>
    </footer>
  </div>
}

// ---------- 填写 ----------
function FormPage({ draft, patch, snapshot }: { draft: CharacterDraft; patch(next: Partial<CharacterDraft>): void; snapshot: Snapshot }) {
  return <div className="wizard-form">
    <div className="wizard-form-main">
      <input className="wizard-name" value={draft.name} maxLength={20} autoFocus aria-label="名字" placeholder="名字" onChange={e => patch({ name: e.target.value })}/>
      <textarea rows={7} maxLength={2000} value={draft.source.description} aria-label="描述" placeholder="TA 是谁、什么性格、长什么样、和你什么关系。写得越多越像" onChange={e => patch({ source: { ...draft.source, description: e.target.value } })}/>
      <label className="wizard-check" title={DISCLAIMER}><input type="checkbox" checked={draft.disclaimerAccepted} onChange={e => patch({ disclaimerAccepted: e.target.checked })}/>仅个人非商业使用，涉及他人作品或肖像已获授权</label>
    </div>
    <Reference assetId={draft.source.imageAssetId} snapshot={snapshot} onChange={id => patch({ source: { ...draft.source, imageAssetId: id } })}/>
  </div>
}
/** 参考图 (optional): any picture format; AI draws from it, never uses it as is. */
function Reference({ assetId, snapshot, onChange }: { assetId?: string; snapshot: Snapshot; onChange(id?: string): void }) {
  const [picking, setPicking] = useState(false)
  const asset = assetId ? snapshot.assets.find(a => a.id === assetId) : undefined
  return <div className="wizard-reference">
    <button type="button" className="wizard-reference-art" aria-label={asset ? '换一张参考图' : '上传参考图'} onClick={() => setPicking(true)}>
      {asset ? <img src={asset.thumbnail || asset.url} alt=""/> : <><ImagePlus size={22}/><span>参考图</span><small>可不传</small></>}
    </button>
    {asset && <button type="button" className="text-button" onClick={() => onChange(undefined)}><X size={13}/>去掉</button>}
    {picking && <AssetPicker title="选择参考图" confirm="用这张" kinds={['image']} assets={snapshot.assets} importPurpose="generation" onClose={() => setPicking(false)} onPick={([c]) => { onChange(c.asset.id); setPicking(false) }}/>}
  </div>
}

// ---------- 结果 ----------
function ResultPage({ draft, patch, snapshot, items, busy, appearance, setAppearance, again, onSaveCard }: {
  draft: CharacterDraft; patch(next: Partial<CharacterDraft>): void; snapshot: Snapshot; items: Partial<Record<ItemId, Item>>; busy: boolean
  appearance: string; setAppearance(v: string): void; again(item: ItemId): void; onSaveCard(): void
}) {
  const url = (id?: string) => id ? snapshot.assets.find(a => a.id === id)?.url : undefined
  const candidates = draft.id ? snapshot.characters?.candidates?.[draft.id] ?? {} : {}
  const cover = url(draft.portraitAssetId), sheet = url(draft.turnaroundAssetId), avatar = url(draft.avatarAssetId)
  const redo = (item: ItemId, label: string) => <button className="text-button" disabled={busy || items[item]?.state === 'run'} onClick={() => again(item)}><RefreshCw size={13}/>{label}</button>
  return <div className="wizard-result">
    <section className="wizard-result-art" aria-label="形象">
      <Slot item={items.cover} empty={!cover} label="全身图">{cover && <img className="wizard-cover" src={cover} alt=""/>}</Slot>
      <div className="wizard-result-side">
        <div className="wizard-avatar-row">
          {items.avatar?.state === 'run' ? <span className="wizard-avatar"><Loader2 size={16} className="spin"/></span>
            : avatar ? <img className="wizard-avatar own" src={avatar} alt="头像"/> : <span className="wizard-avatar">{draft.name.slice(0, 1) || 'TA'}</span>}
          {items.avatar?.state === 'error' ? <small className="character-error">{items.avatar.error}</small> : <small>头像</small>}
          {redo('avatar', '重画头像')}
        </div>
        <Slot item={items.turnaround} empty={!sheet} label="三视图">{sheet && <img className="wizard-sheet" src={sheet} alt=""/>}</Slot>
        <input value={appearance} maxLength={1000} aria-label="外观" placeholder="外观（可改，重新生成时照这个画）" onChange={e => setAppearance(e.target.value)}/>
        <div className="wizard-row">{redo('cover', '重画全身图')}{redo('turnaround', '重画三视图')}</div>
        <Picks ids={candidates.cover} chosen={draft.portraitAssetId} snapshot={snapshot} kind="cover" id={draft.id}/>
      </div>
    </section>
    <section className="wizard-result-card" aria-label="人设">
      <Slot item={items.card} empty={!draft.card.persona.trim()} label="人设">
        <textarea rows={6} maxLength={4000} value={draft.card.persona} aria-label="人设" onChange={e => patch({ card: { ...draft.card, persona: e.target.value } })} onBlur={onSaveCard}/>
        <input value={draft.card.greeting} maxLength={300} aria-label="开场白" placeholder="开场白" onChange={e => patch({ card: { ...draft.card, greeting: e.target.value } })} onBlur={onSaveCard}/>
      </Slot>
      <div className="wizard-row">{redo('card', '重写人设')}</div>
      <VoiceRow draft={draft}/>
    </section>
  </div>
}
/** One result: a spinner while it is being made, the reason when it failed, else its content. */
function Slot({ item, empty, label, children }: { item?: Item; empty: boolean; label: string; children: ReactNode }) {
  if (item?.state === 'run' || (item?.state === 'wait' && empty)) return <div className="wizard-slot busy"><Loader2 size={18} className="spin"/>{item.state === 'run' ? `正在生成${label}` : `等待生成${label}`}</div>
  if (item?.state === 'error') return <div className="wizard-slot error" role="alert">{label}：{item.error}</div>
  if (empty) return <div className="wizard-slot">还没有{label}</div>
  return <>{children}</>
}
/** The last few pictures of one kind: a click puts that one back. */
function Picks({ ids = [], chosen, snapshot, kind, id }: { ids?: string[]; chosen?: string; snapshot: Snapshot; kind: CharacterImageKind; id?: string }) {
  const list = useMemo(() => [...ids].reverse().filter(x => x !== chosen).flatMap(x => { const a = snapshot.assets.find(y => y.id === x); return a ? [a] : [] }), [ids, chosen, snapshot.assets])
  if (!list.length || !id) return null
  return <div className="wizard-picks" aria-label="之前的图">{list.map(a => <button key={a.id} title="换回这张" onClick={() => void window.too.request({ type: 'character.image.use', id, kind, assetId: a.id })}><img src={a.thumbnail || a.url} alt=""/></button>)}</div>
}
/** Her voice: the recording added in the character editor, else the default local voice. */
function VoiceRow({ draft }: { draft: CharacterDraft }) {
  const player = useRef<HTMLAudioElement | undefined>(undefined)
  useEffect(() => () => player.current?.pause(), [])
  const listen = () => { if (!draft.voice.referenceAssetId) return; player.current?.pause(); player.current = new Audio(`too-asset://media/${draft.voice.referenceAssetId}`); void player.current.play().catch(() => {}) }
  return <div className="wizard-voice-row">
    <span className="wizard-label">音色</span>
    {draft.voice.referenceAssetId ? <><span>TA 自己的声音</span><button className="text-button" onClick={listen}><Play size={13}/>试听</button></> : <span>默认声音（可在角色编辑里添加录音）</span>}
  </div>
}
