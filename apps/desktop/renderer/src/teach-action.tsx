import { useState } from 'react'
import { Sparkles } from 'lucide-react'
import type { Asset } from '../../../../packages/contracts/index.ts'
import { Modal } from './ui/dialog.tsx'

const ideas = ['跳舞', '比心', '转圈', '鞠躬', '伸懒腰', '加油']

/** Name a video as one of 图零零's chat actions; saying the name (or the model choosing it) plays the video. */
export function TeachActionDialog({ asset, onClose, onDone }: { asset: Asset; onClose(): void; onDone(label: string): void }) {
  const [label, setLabel] = useState(''), [saving, setSaving] = useState(false), [error, setError] = useState('')
  async function save() {
    const value = label.trim(); if (!value || saving) return
    setSaving(true); setError('')
    const reply = await window.too.tuling({ type: 'action-add', assetId: asset.id, label: value })
    setSaving(false)
    if (reply.ok) onDone(value); else setError(reply.error)
  }
  return <Modal title="添加为动作" className="teach-action-dialog" dismissible={!saving} onClose={onClose}>
    <form onSubmit={e => { e.preventDefault(); void save() }}>
      <div className="teach-action-body">
        <img src={asset.thumbnail} alt=""/>
        <div>
          <label>给这个动作起个名字<input autoFocus maxLength={12} value={label} placeholder="比如：跳舞" aria-label="动作名字" onChange={e => setLabel(e.target.value)}/></label>
          <div className="teach-action-ideas">{ideas.map(i => <button type="button" key={i} className={label === i ? 'selected' : ''} onClick={() => setLabel(i)}>{i}</button>)}</div>
          <p>聊天时说“{label.trim() || '名字'}”，或 TA 认为合适时，会播放这段视频。可在 角色设置 → 人设 里删除。</p>
          {error && <p className="teach-action-error" role="alert">{error}</p>}
        </div>
      </div>
      <footer className="modal-actions"><span/><button type="button" disabled={saving} onClick={onClose}>取消</button><button type="submit" className="primary" disabled={saving || !label.trim()}><Sparkles size={14}/>教会 TA</button></footer>
    </form>
  </Modal>
}
