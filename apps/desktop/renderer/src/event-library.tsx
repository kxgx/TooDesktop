import { useState } from 'react'
import { Clapperboard, Copy, Film, ListVideo, Plus, Upload } from 'lucide-react'
import type { Asset, EventDraft, Snapshot } from '../../../../packages/contracts/index.ts'
import { Modal } from './ui/dialog.tsx'
import { AssetPicker } from './asset-picker.tsx'
import { friendlyAssetName } from './asset-name.ts'

export function EventNavigation({ snapshot, currentId, library, onLibrary, onNew, onEdit }: { snapshot: Snapshot; currentId?: string; library: boolean; onLibrary(): void; onNew(): void; onEdit(spec: EventDraft): void }) {
  const items = new Map(snapshot.drafts.map(record => [record.spec.id, { spec: record.spec, at: record.updatedAt }]))
  for (const revision of snapshot.published) if (!items.has(revision.spec.id)) items.set(revision.spec.id, { spec: revision.spec, at: revision.publishedAt })
  const recent = [...items.values()].sort((a, b) => b.at.localeCompare(a.at)).slice(0, 8)
  const current = currentId && items.get(currentId)
  if (current && !recent.includes(current)) recent.splice(7, 1, current)
  return <>
    <div className="studio-nav-heading">桌面演出<button className="icon-button" aria-label="新建演出" title="新建演出或导入作品包" onClick={onNew}><Plus size={13}/></button></div>
    <button title="作品与草稿" className={library ? 'active' : ''} onClick={onLibrary}><ListVideo size={14}/><span>作品与草稿</span></button>
    <div className="studio-nav-heading event-recent-heading">最近编辑<span>{items.size} 个作品</span></div>
    {recent.map(({ spec, at }) => {
      const published = snapshot.published.some(revision => revision.spec.id === spec.id)
      const asset = snapshot.assets.find(asset => asset.id === spec.assetId)
      const date = new Date(at).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
      return <button key={spec.id} data-event-id={spec.id} aria-current={!library && currentId === spec.id ? 'page' : undefined} className={`event-recent ${!library && currentId === spec.id ? 'active' : ''}`} title={`${spec.name || '未命名演出'} · ${date}${asset ? ` · ${asset.name}` : ''}`} onClick={() => onEdit(spec)}>
        {asset ? <img src={asset.thumbnail} alt=""/> : <Clapperboard size={24}/>}
        <span><strong>{spec.name || '未命名演出'}</strong><small>{published ? '已发布' : '草稿'} · {date}</small></span>
      </button>
    })}
    {!recent.length && <p className="event-navigation-empty">还没有作品。点击加号新建，或导入已有作品包。</p>}
    {items.size > 8 && <button className="event-view-all" onClick={onLibrary}>查看全部 {items.size} 个作品</button>}
  </>
}

export function NewEventDialog({ assets, names, onCreate, onImport, onClose, copyDiagnostics }: { assets: Asset[]; names: string[]; onCreate(name: string, asset?: Asset): Promise<void>; onImport(): void; onClose(): void; copyDiagnostics(): void }) {
  const videos = assets.filter(asset => asset.kind === 'video')
  const [name, setName] = useState(() => { let next = '新的桌面演出', number = 2; while (names.includes(next)) next = `新的桌面演出 ${number++}`; return next })
  // The newest AI result is the most likely background; the shared picker lists everything else.
  const [assetId, setAssetId] = useState(() => [...videos].sort((a, b) => b.createdAt.localeCompare(a.createdAt)).find(v => v.source === 'generated')?.id || ''), [saving, setSaving] = useState(false), [error, setError] = useState(''), [picking, setPicking] = useState(false)
  const asset = videos.find(video => video.id === assetId)
  return <Modal title="新建演出" className="new-event-dialog" dismissible={!saving} onClose={() => { if (!saving) onClose() }}>
    <form onSubmit={event => { event.preventDefault(); if (saving || !name.trim()) return; setSaving(true); setError(''); void onCreate(name.trim(), asset).catch(error => setError(error instanceof Error ? error.message : String(error))).finally(() => setSaving(false)) }}>
      <div className="new-event-fields"><label>作品名称<input autoFocus aria-label="新作品名称" maxLength={120} value={name} disabled={saving} onChange={event => setName(event.target.value)}/></label>
        <div className="new-event-video"><span>背景视频</span><div><button type="button" disabled={saving} onClick={() => setPicking(true)}><Film size={14}/>{asset ? '换一个视频' : '选择视频'}</button>{asset && <button type="button" className="text-button" disabled={saving} onClick={() => setAssetId('')}>稍后再选</button>}</div></div>
        <div className="new-event-media">{asset ? <img src={asset.thumbnail} alt="所选视频预览"/> : <Film size={28}/>}<div><strong>{asset ? friendlyAssetName(asset) : '先编排动作，稍后选择视频'}</strong><p>{asset ? `${(asset.durationMs! / 1000).toFixed(1)} 秒 · ${asset.width} × ${asset.height}` : '创建后也可以在编辑器中导入或更换素材。'}</p></div></div>
        {error && <div className="new-event-error" role="alert"><span>{error}</span><button type="button" onClick={copyDiagnostics}><Copy size={13}/>复制诊断</button></div>}
      </div>
      {picking && <AssetPicker title="选择背景视频" confirm="用这个视频" assets={assets} onClose={() => setPicking(false)} onPick={([picked]) => { setAssetId(picked.asset.id); setPicking(false) }}/>}
      <footer className="modal-actions"><button type="button" className="text-button" disabled={saving} onClick={onImport}><Upload size={14}/>从作品包导入</button><span/><button type="button" disabled={saving} onClick={onClose}>取消</button><button type="submit" className="primary" disabled={saving || !name.trim()}>{saving ? '正在创建…' : '创建演出'}</button></footer>
    </form>
  </Modal>
}
