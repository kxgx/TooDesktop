import { useEffect, useState } from 'react'
import { Check, Heart, ImagePlus, Loader2, Pencil, Sparkles, Trash2, Upload } from 'lucide-react'
import type { CharacterOutfit } from '../../../../packages/core/character-catalog.ts'
import type { Asset, Command, Snapshot } from '../../../../packages/contracts/index.ts'
import { Modal } from './ui/dialog.tsx'
import { AssetPicker } from './asset-picker.tsx'
import type { TulingState } from '../../../../packages/contracts/tuling.ts'

/** Add your own outfit to the wardrobe: a name and a picture (from the library or the computer). */
export function CustomOutfitDialog({ snapshot, request, editing, characterId, onClose }: { snapshot: Snapshot; request(c: Command, message?: string): Promise<unknown>; editing?: CharacterOutfit; /** Whose outfit a new one is (default 图零零). */ characterId?: string; onClose(): void }) {
  const record = editing && snapshot.desktop.customOutfits.find(o => o.id === editing.id)
  const [name, setName] = useState(record?.name ?? ''), [assetId, setAssetId] = useState(record?.assetId)
  const [busy, setBusy] = useState(false), [error, setError] = useState(''), [confirmRemove, setConfirmRemove] = useState(false)
  const picture: Asset | undefined = snapshot.assets.find(a => a.id === assetId)
  // A new outfit: the user's own picture, or one drawn by the local picture model on her turnaround / picture.
  const record0 = characterId && characterId !== 'tuling' ? snapshot.characters?.characters.find(c => c.id === characterId) : undefined
  const owner = record0 ? { id: record0.id, name: record0.name } : { id: 'tuling', name: '图零零' }
  const canDraw = !editing && (!record0 || !!(record0.turnaroundAssetId || record0.portraitAssetId || record0.source.imageAssetId))
  const [picking, setPicking] = useState(false)
  async function run(command: Command, message: string) {
    setBusy(true); setError('')
    try { await request(command, message); onClose() } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy(false) }
  }
  /** Keep the chosen picture as her outfit. */
  async function saveDrawn() {
    if (!owner || !assetId) return
    const title = name.trim() || '新装扮'
    setBusy(true); setError('')
    try {
      await request({ type: 'desktop.outfit.custom.save', ...(owner.id !== 'tuling' ? { characterId: owner.id } : {}), name: title, assetId }, `已添加装扮：${title}`)
      if (drawn.includes(assetId)) await window.too.request({ type: 'character.image.use', id: owner.id, kind: 'outfit', assetId })
      onClose()
    } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy(false) }
  }
  const drawn = snapshot.characters?.candidates?.[owner.id]?.outfit ?? []
  if (!editing) return <Modal title="添加装扮" className="custom-outfit-dialog" onClose={onClose}>
    {canDraw && <AiOutfit snapshot={snapshot} owner={owner} chosen={assetId} onChoose={setAssetId} onName={text => { if (!name.trim()) setName(text.slice(0, 12)) }}/>}
    <div className="custom-outfit-own">
      <span className="custom-outfit-picture">{picture ? <img src={picture.url} alt=""/> : <ImagePlus size={28}/>}</span>
      <button type="button" className="text-button" onClick={() => setPicking(true)}><Upload size={14}/>{canDraw ? '或者用自己的图片' : '选择图片'}</button>
    </div>
    {assetId && <div className="custom-outfit-fields ai"><input value={name} maxLength={30} placeholder="装扮名称" aria-label="装扮名称" onChange={e => setName(e.target.value)}/></div>}
    {error && <p className="custom-outfit-error" role="alert">{error}</p>}
    <footer className="modal-actions"><span/>
      <button className="primary" disabled={busy || !assetId} onClick={() => void saveDrawn()}>{busy ? '请稍候…' : '添加'}</button>
    </footer>
    {picking && <AssetPicker title="选择装扮图片" confirm="用这张" kinds={['image']} assets={snapshot.assets} onClose={() => setPicking(false)} onPick={([c]) => { setAssetId(c.asset.id); setPicking(false) }}/>}
  </Modal>
  // Editing: the name, or delete it.
  return <Modal title="修改装扮" className="custom-outfit-dialog" onClose={onClose}>
    <form className="custom-outfit-body" onSubmit={e => { e.preventDefault(); if (name.trim() && assetId) void run({ type: 'desktop.outfit.custom.save', ...(editing ? { outfitId: editing.id } : {}), ...(characterId && !editing ? { characterId } : {}), name: name.trim(), assetId }, editing ? '装扮已更新' : `已添加装扮：${name.trim()}`) }}>
      <span className="custom-outfit-picture">{picture ? <img src={picture.url} alt=""/> : <ImagePlus size={28}/>}</span>
      <div className="custom-outfit-fields">
        <label>装扮名称<input autoFocus value={name} maxLength={30} placeholder="例如：夏日泳装" aria-label="装扮名称" onChange={e => setName(e.target.value)}/></label>
        {error && <p className="custom-outfit-error" role="alert">{error}</p>}
      </div>
      <footer className="modal-actions">
        {editing ? (confirmRemove
          ? <><span>删掉后，它的内容还在素材库里。</span><button type="button" className="danger" disabled={busy} onClick={() => void run({ type: 'desktop.outfit.custom.remove', outfitId: editing.id }, `已删除装扮：${editing.name}`)}>确定删除</button></>
          : <button type="button" className="text-button" onClick={() => setConfirmRemove(true)}><Trash2 size={14}/>删除这套装扮</button>) : <span/>}
        <button type="button" onClick={onClose}>取消</button>
        <button type="submit" className="primary" disabled={busy || !name.trim() || !assetId}>{busy ? '请稍候…' : editing ? '保存' : '添加'}</button>
      </footer>
    </form>
  </Modal>
}

/** The stage for an outfit the user added: their picture as is (the 3D turn needs specially prepared art). */
export function CustomOutfitStage({ outfit, favorites, pending, onFavorite, onEdit, ownerName }: { outfit: CharacterOutfit; favorites: string[]; pending: boolean; onFavorite(id: string, favorite: boolean): void; onEdit(): void; /** Whose outfit it is (R027); 图零零 when absent. */ ownerName?: string }) {
  return <section className="character-stage-room" aria-label="角色换装预览">
    <div className="character-stage custom-outfit-stage" data-outfit={outfit.id} data-state="ready">
      <header className="character-stage-description"><span>{ownerName ?? '图零零'} · {outfit.series}</span><div className="character-stage-heading"><h2 aria-live="polite">{outfit.name}</h2><div className="character-stage-controls">
        <button className="character-stage-favorite text-button" aria-label="收藏当前装扮" title={favorites.includes(outfit.id) ? '取消收藏' : '收藏装扮'} aria-pressed={favorites.includes(outfit.id)} disabled={pending} onClick={() => onFavorite(outfit.id, !favorites.includes(outfit.id))}><Heart size={14}/></button>
        <button className="text-button" aria-label="修改这套装扮" title="修改名称、图片或删除" disabled={pending} onClick={onEdit}><Pencil size={14}/></button>
      </div></div><p>{outfit.description}</p></header>
      {outfit.cover ? <img className="character-stage-fallback custom-outfit-art" src={outfit.cover} alt={`${ownerName ?? '图零零'} · ${outfit.name}`}/> : <div className="character-stage-caption" role="status">图片已不在素材库，点铅笔换一张。</div>}
    </div>
  </section>
}


/** AI 做一套: the clothes in words and / or a picture of them, drawn on her; the pictures made so far to choose from. */
function AiOutfit({ snapshot, owner, chosen, onChoose, onName }: { snapshot: Snapshot; owner: { id: string; name: string }; chosen?: string; onChoose(id: string): void; onName(text: string): void }) {
  const [text, setText] = useState(''), [clothes, setClothes] = useState<string>(), [picking, setPicking] = useState(false), [busy, setBusy] = useState(false), [error, setError] = useState('')
  const [state, setState] = useState<TulingState>()
  useEffect(() => { void window.too.tuling({ type: 'state' }).then(r => { if (r.ok) setState(r.state) }) }, [])
  const candidates = (snapshot.characters?.candidates?.[owner.id]?.outfit ?? []).flatMap(id => { const a = snapshot.assets.find(x => x.id === id); return a ? [a] : [] }).reverse()
  const reference = clothes ? snapshot.assets.find(a => a.id === clothes) : undefined
  async function draw() {
    setBusy(true); setError('')
    try { const r = await window.too.request({ type: 'character.image', id: owner.id, kind: 'outfit', appearance: text.trim(), ...(clothes ? { referenceAssetId: clothes } : {}) }); if (!r.ok) throw new Error(r.error); onChoose((r.data as { assetId: string }).assetId); onName(text.trim()) }
    catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy(false) }
  }
  return <div className="custom-outfit-ai">
    <div className="custom-outfit-ai-input">
      <textarea rows={3} maxLength={1000} value={text} placeholder="新衣服什么样，比如：白色连衣裙，草帽" aria-label="新衣服的样子" onChange={e => setText(e.target.value)}/>
      <button type="button" className="custom-outfit-ref" aria-label={reference ? '换一张衣服参考图' : '衣服参考图'} onClick={() => setPicking(true)}>{reference ? <img src={reference.thumbnail || reference.url} alt=""/> : <><ImagePlus size={18}/><small>衣服参考图</small></>}</button>
    </div>
    <div className="custom-outfit-ai-actions">{state?.settings.mode === 'local' && state.localImage && !state.localImage.ready && <small>{state.localImage.note}{state.localImage.canDownload && <button className="text-button" onClick={() => window.dispatchEvent(new CustomEvent('too:open-settings', { detail: 'models' }))}>下载</button>}</small>}<button className="primary" disabled={busy || (!text.trim() && !clothes)} onClick={() => void draw()}>{busy ? <Loader2 size={14} className="spin"/> : <Sparkles size={14}/>}{busy ? '正在生成…' : candidates.length ? '再生成一张' : 'AI 生成'}</button></div>
    {error && <p className="custom-outfit-error" role="alert">{error}</p>}
    {!!candidates.length && <div className="custom-outfit-candidates">{candidates.map(a => <button type="button" key={a.id} className={a.id === chosen ? 'chosen' : ''} aria-pressed={a.id === chosen} onClick={() => onChoose(a.id)}><img src={a.url} alt=""/>{a.id === chosen && <Check size={14}/>}</button>)}</div>}
    {picking && <AssetPicker title="衣服参考图" confirm="用这张" kinds={['image']} assets={snapshot.assets} importPurpose="generation" onClose={() => setPicking(false)} onPick={([c]) => { setClothes(c.asset.id); setPicking(false) }}/>}
  </div>
}
