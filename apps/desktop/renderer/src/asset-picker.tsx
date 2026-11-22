import { useMemo, useState } from 'react'
import { AudioLines, Check, Copy, Film, FolderOpen, Image, Search, Sparkles } from 'lucide-react'
import type { Asset } from '../../../../packages/contracts/index.ts'
import { Modal } from './ui/dialog.tsx'
import { friendlyAssetName } from './asset-name.ts'
import './asset-picker.css'

/** One thing that can be picked: a library asset, or (in AI 创作) the output of a canvas node. */
export type AssetChoice = { key: string; asset: Asset; nodeId?: string; label?: string }
type Group = 'all' | 'canvas' | 'generated' | 'import' | 'sample'
const groupLabels: Record<Group, string> = { all: '全部', canvas: '画布', generated: 'AI 生成', import: '我导入的', sample: '内置' }
const emptyText: Record<Group, string> = {
  all: '还没有素材。点左下角“从电脑导入…”，选电脑里的视频或图片。',
  canvas: '画布上还没有可用的结果。',
  generated: '还没有 AI 生成的内容。在“AI 创作”里生成，或在在线版下载的结果都会出现在这里。',
  import: '还没有导入过素材。点左下角“从电脑导入…”。',
  sample: '内置内容还在准备中。',
}
const kindLabels: Record<Asset['kind'], string> = { video: '视频', image: '图片', audio: '音频' }
const groupOf = (c: AssetChoice): Group => c.nodeId ? 'canvas' : c.asset.source === 'generated' ? 'generated' : c.asset.source === 'sample' ? 'sample' : 'import'

/**
 * The only picker for choosing media anywhere in the app (图零零日常, 我的壁纸, new events, her chat actions,
 * music videos, AI 创作 references). Same layout everywhere: source tabs, type filter, search, multi-select when
 * the caller allows it, and import from the computer — imported files appear and are selected right away.
 */
export function AssetPicker({ title, confirm = '选择', assets = [], choices: extraChoices = [], kinds = ['video'], multiple = false, exclude, importPurpose, onPick, onClose }: {
  title: string; confirm?: string
  /** Library assets to offer. */ assets?: Asset[]
  /** Extra non-library choices (AI 创作 canvas outputs). */ choices?: AssetChoice[]
  kinds?: Asset['kind'][]; multiple?: boolean; exclude?: ReadonlySet<string>
  importPurpose?: 'wallpaper' | 'generation'
  onPick(picked: AssetChoice[]): void | Promise<void>; onClose(): void
}) {
  const [imported, setImported] = useState<Asset[]>([])
  const all = useMemo(() => {
    const seen = new Set<string>(), list: AssetChoice[] = []
    for (const c of [...extraChoices, ...[...imported, ...assets].map((asset): AssetChoice => ({ key: asset.id, asset }))]) {
      if (seen.has(c.key) || !kinds.includes(c.asset.kind) || (!c.nodeId && exclude?.has(c.asset.id))) continue
      seen.add(c.key); list.push(c)
    }
    return list.sort((a, b) => Number(!!b.nodeId) - Number(!!a.nodeId) || b.asset.createdAt.localeCompare(a.asset.createdAt))
  }, [assets, extraChoices, imported, kinds, exclude])
  const groups = (['all', 'canvas', 'generated', 'import', 'sample'] as const).filter(g => g === 'all' || g !== 'canvas' || all.some(c => c.nodeId))
  const [group, setGroup] = useState<Group>('all'), [kind, setKind] = useState<Asset['kind'] | 'all'>('all')
  const [query, setQuery] = useState(''), [chosen, setChosen] = useState<string[]>([])
  const [importing, setImporting] = useState(false), [busy, setBusy] = useState(false), [error, setError] = useState('')
  const inGroup = (c: AssetChoice, g: Group) => g === 'all' || groupOf(c) === g
  const list = all.filter(c => inGroup(c, group) && (kind === 'all' || c.asset.kind === kind) && `${c.asset.name} ${friendlyAssetName(c.asset)} ${c.label || ''}`.toLowerCase().includes(query.trim().toLowerCase()))
  const picked = all.filter(c => chosen.includes(c.key))
  const toggle = (key: string) => setChosen(c => c.includes(key) ? c.filter(x => x !== key) : multiple ? [...c, key] : [key])
  async function finish(items: AssetChoice[]) {
    if (!items.length || busy) return
    setBusy(true); setError('')
    try { await onPick(items) } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setBusy(false) }
  }
  async function importFiles() {
    setImporting(true); setError('')
    try {
      const reply = await window.too.request({ type: 'assets.import', ...(importPurpose ? { purpose: importPurpose } : {}) })
      if (!reply.ok) throw new Error(reply.error)
      const all = (reply.data as Asset[] | undefined) || [], fresh = all.filter(a => kinds.includes(a.kind))
      // Imported, but not what this picker takes (a video in a picture picker): say so instead of doing nothing.
      if (!fresh.length) { if (all.length) setError(`这里要选${kinds.map(k => kindLabels[k]).join('或')}，导入的文件已放进素材库`); return }
      setImported(previous => [...fresh, ...previous]); setGroup('import'); setKind('all'); setQuery('')
      setChosen(c => multiple ? [...new Set([...c, ...fresh.map(a => a.id)])] : [fresh[0].id])
    } catch (e) { setError(e instanceof Error ? e.message : String(e)) } finally { setImporting(false) }
  }
  return <Modal title={title} className="asset-picker" onClose={onClose}>
    <div className="asset-picker-bar">
      <div className="tabs" role="tablist" aria-label="素材来源">{groups.map(g => <button key={g} role="tab" aria-selected={group === g} className={group === g ? 'active' : ''} onClick={() => setGroup(g)}>{g === 'generated' && <Sparkles size={13}/>}{groupLabels[g]}<small>{all.filter(c => inGroup(c, g)).length}</small></button>)}</div>
      {kinds.length > 1 && <div className="segmented asset-picker-kinds" aria-label="素材类型">{(['all', ...kinds] as const).map(k => <button key={k} aria-pressed={kind === k} onClick={() => setKind(k)}>{k === 'all' ? '全部类型' : kindLabels[k]}</button>)}</div>}
      <label className="asset-picker-search"><Search size={14}/><input autoFocus value={query} placeholder="搜索名称" aria-label="搜索素材" onChange={e => setQuery(e.target.value)}/></label>
    </div>
    <div className="asset-picker-grid" role="listbox" aria-multiselectable={multiple} aria-label={groupLabels[group]}>
      {list.map(c => <button key={c.key} role="option" aria-selected={chosen.includes(c.key)} className={chosen.includes(c.key) ? 'selected' : ''} onClick={() => toggle(c.key)} onDoubleClick={() => { if (!multiple) void finish([c]) }}>
        <span className="asset-picker-thumb">{c.asset.kind === 'audio' ? <span className="asset-picker-audio"><AudioLines size={26}/></span> : <img src={c.asset.thumbnail} alt="" loading="lazy"/>}{chosen.includes(c.key) && <i><Check size={14}/></i>}<em>{c.asset.kind === 'video' ? <><Film size={11}/>{((c.asset.durationMs || 0) / 1000).toFixed(1)} 秒</> : c.asset.kind === 'audio' ? <><AudioLines size={11}/>{((c.asset.durationMs || 0) / 1000).toFixed(1)} 秒</> : <><Image size={11}/>{c.asset.width} × {c.asset.height}</>}</em></span>
        <span className="asset-picker-name" title={c.asset.name}>{c.label ? `${c.label} · ` : ''}{friendlyAssetName(c.asset)}</span>
      </button>)}
      {!list.length && <p className="asset-picker-empty">{query ? '没有找到相关素材，换个关键词试试。' : emptyText[group]}</p>}
    </div>
    <footer className="modal-actions">
      <button type="button" className="text-button" disabled={importing} onClick={() => void importFiles()}><FolderOpen size={14}/>{importing ? '正在导入…' : '从电脑导入…'}</button>
      <span className="asset-picker-count" role={error ? 'alert' : undefined}>{error || (chosen.length ? `已选 ${chosen.length} 个` : multiple ? '可以选多个' : '')}</span>
      {error && <button type="button" onClick={() => void window.too.request({ type: 'app.copy-diagnostics' }).then(reply => setError(reply.ok ? '诊断信息已复制' : reply.error))}><Copy size={13}/>复制诊断</button>}
      <button type="button" onClick={onClose}>取消</button>
      <button type="button" className="primary" disabled={!picked.length || busy} onClick={() => void finish(picked)}>{busy ? '请稍候…' : confirm}</button>
    </footer>
  </Modal>
}
