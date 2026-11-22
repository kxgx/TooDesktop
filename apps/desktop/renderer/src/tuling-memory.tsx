import { useEffect, useState } from 'react'
import { Pencil, Pin, PinOff, Plus, Trash2, Undo2, X } from 'lucide-react'
import type { TulingCommand, TulingMemory, TulingMemoryNote, TulingState } from '../../../../packages/contracts/tuling.ts'
import './tuling-memory.css'

const kinds: { id: TulingMemory['kind']; label: string }[] = [{ id: 'profile', label: '关于你' }, { id: 'promise', label: '约定' }, { id: 'event', label: '一起经历的事' }]
const day = (iso: string) => { const d = new Date(iso); return `${d.getMonth() + 1}月${d.getDate()}日` }
const dueDay = (due: string) => `${Number(due.slice(5, 7))}月${Number(due.slice(8, 10))}日`

/** Where what she remembers goes while chatting, for the way she runs now. */
function privacy(mode: TulingState['settings']['mode']) {
  if (mode === 'online') return '记忆只保存在这台电脑上。聊天时，相关内容会随消息发给你配置的在线模型。'
  return '记忆只保存在这台电脑上。'
}

/** What the active character remembers about the user (R040): the switch, the list, add / pin / edit / remove. */
export function MemoryPanel({ state }: { state: TulingState }) {
  const [items, setItems] = useState<TulingMemory[]>(), [editing, setEditing] = useState<string>(), [text, setText] = useState('')
  const [adding, setAdding] = useState(''), [removed, setRemoved] = useState<TulingMemory>()
  const [rel, setRel] = useState(''), [editingRel, setEditingRel] = useState(false), [relText, setRelText] = useState('')
  const [confirmClear, setConfirmClear] = useState(false), [error, setError] = useState('')
  const { enabled, receipts } = state.memory
  const load = () => void window.too.tuling({ type: 'memory-list' }).then(r => { if (r.ok) { setItems(r.memories ?? []); setRel(r.relationship ?? '') } })
  useEffect(load, [state.memory.revision, state.character.id])
  useEffect(() => setRemoved(undefined), [state.character.id])
  async function run(command: TulingCommand) {
    setError('')
    const r = await window.too.tuling(command)
    if (!r.ok) setError(r.error); else load()
    return r.ok
  }
  if (!items) return null
  return <div className={`tuling-memory ${enabled ? '' : 'off'}`}>
    <div className="tuling-memory-switches">
      <label className="settings-row"><span>让 TA 记住你们聊过的事<small>{privacy(state.settings.mode)}</small></span><input type="checkbox" checked={enabled} aria-label="让 TA 记住你们聊过的事" onChange={e => void run({ type: 'memory-options', enabled: e.target.checked })}/></label>
      <label className="settings-row"><span>聊天里提示 TA 记住了什么<small>记错了可以在聊天里直接撤销</small></span><input type="checkbox" checked={receipts} disabled={!enabled} aria-label="聊天里提示 TA 记住了什么" onChange={e => void run({ type: 'memory-options', receipts: e.target.checked })}/></label>
    </div>
    {rel && <section className="tuling-memory-rel" aria-label="TA 眼中的你"><h4>TA 眼中的你</h4>
      {editingRel
        ? <form onSubmit={e => { e.preventDefault(); void run({ type: 'memory-relationship', text: relText.trim() }).then(ok => { if (ok) setEditingRel(false) }) }}>
            <textarea autoFocus rows={3} maxLength={300} value={relText} aria-label="修改 TA 眼中的你" onChange={e => setRelText(e.target.value)} onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); setEditingRel(false) } }}/>
            <div><button type="submit">保存</button><button type="button" onClick={() => setEditingRel(false)}>取消</button></div>
          </form>
        : <><p>{rel}</p><div><button className="text-button" onClick={() => { setRelText(rel); setEditingRel(true) }}><Pencil size={13}/>修改</button><button className="text-button" onClick={() => void run({ type: 'memory-relationship', text: '' })}><Trash2 size={13}/>清除</button></div></>}
      <small>TA 每天整理一次记忆时写的。</small>
    </section>}
    {!enabled && <p className="tuling-memory-note">记忆已关闭：TA 不会使用已有的记忆，也不会记下新的事。已有的记忆保留，重新打开后继续使用。</p>}
    <form className="tuling-memory-add" onSubmit={e => { e.preventDefault(); const t = adding.trim(); if (t) void run({ type: 'memory-add', text: t }).then(ok => { if (ok) setAdding('') }) }}>
      <input value={adding} maxLength={200} placeholder="告诉 TA 一件事，例如：我喜欢被叫阿枫" aria-label="告诉 TA 一件事" onChange={e => setAdding(e.target.value)}/>
      <button type="submit" disabled={!adding.trim()}><Plus size={14}/>记住</button>
    </form>
    {error && <p className="settings-notice" role="alert">{error}</p>}
    {removed && <div className="tuling-memory-undo" role="status"><span>已删除：{removed.text}</span><button className="text-button" onClick={() => { const m = removed; setRemoved(undefined); void run({ type: 'memory-restore', id: m.id }) }}><Undo2 size={13}/>撤销</button></div>}
    {!items.length && <p className="tuling-memory-empty">还没有记住什么。和 TA 多聊聊，或者在上面告诉 TA 一件事。</p>}
    {kinds.map(k => { const list = items.filter(m => m.kind === k.id || (k.id === 'event' && m.kind === 'diary')); if (!list.length) return null
      if (k.id === 'event') list.sort((a, b) => b.createdAt.localeCompare(a.createdAt))
      if (k.id === 'promise') list.sort((a, b) => (a.due ?? '9').localeCompare(b.due ?? '9'))
      return <section key={k.id} className="tuling-memory-group"><h4>{k.label}<small>{list.length}</small></h4>
        <ul>{list.map(m => <li key={m.id} className={m.pinned ? 'pinned' : ''}>
          {editing === m.id
            ? <form onSubmit={e => { e.preventDefault(); if (text.trim()) void run({ type: 'memory-edit', id: m.id, text: text.trim() }).then(ok => { if (ok) setEditing(undefined) }) }}>
                <input autoFocus value={text} maxLength={200} aria-label="修改记忆" onChange={e => setText(e.target.value)} onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); setEditing(undefined) } }}/>
                <button type="submit" disabled={!text.trim()}>保存</button><button type="button" onClick={() => setEditing(undefined)}>取消</button>
              </form>
            : <><span className="tuling-memory-text">{m.text}<small>{m.due ? dueDay(m.due) + ' · ' : ''}{m.kind === 'diary' ? day(m.createdAt) + '的日记' : m.via === 'manual' ? '你告诉 TA 的' : day(m.createdAt) + '记下'}{m.pinned ? ' · 一定记住' : ''}</small></span>
                <button className={`icon-button ${m.pinned ? 'on' : ''}`} title={m.pinned ? '取消“一定记住”' : '一定记住（TA 不会自己改掉或删掉）'} aria-label={m.pinned ? `取消一定记住：${m.text}` : `一定记住：${m.text}`} aria-pressed={!!m.pinned} onClick={() => void run({ type: 'memory-pin', id: m.id, pinned: !m.pinned })}>{m.pinned ? <PinOff size={13}/> : <Pin size={13}/>}</button>
                <button className="icon-button" title="修改" aria-label={`修改：${m.text}`} onClick={() => { setEditing(m.id); setText(m.text) }}><Pencil size={13}/></button>
                <button className="icon-button" title="删除" aria-label={`删除：${m.text}`} onClick={() => void run({ type: 'memory-remove', id: m.id }).then(ok => { if (ok) setRemoved(m) })}><Trash2 size={13}/></button></>}
        </li>)}</ul>
      </section> })}
    {items.length > 0 && <div className="tuling-memory-actions">{confirmClear
      ? <><span>清除 TA 的全部 {items.length} 条记忆？此操作无法撤销。</span><button onClick={() => setConfirmClear(false)}>取消</button><button className="danger" onClick={() => { setConfirmClear(false); setRemoved(undefined); void run({ type: 'memory-clear' }) }}>清除</button></>
      : <button className="text-button danger" onClick={() => setConfirmClear(true)}><Trash2 size={13}/>清除全部记忆</button>}</div>}
  </div>
}

/** “TA 记住了：…” in the chat, with 撤销. */
export function MemoryNoteLine({ note, onUndo }: { note: TulingMemoryNote; onUndo(): void }) {
  const added = note.lines.filter(l => l.kind === 'added'), removed = note.lines.filter(l => l.kind === 'removed')
  return <div className="tuling-memory-line" role="status">
    <span>
      {added.length > 0 && <>TA 记住了：{added.map(l => l.text).join('；')}</>}
      {added.length > 0 && removed.length > 0 && '　'}
      {removed.length > 0 && <>TA 忘掉了：{removed.map(l => l.text).join('；')}</>}
      {note.more > 0 && `　等 ${note.more + note.lines.length} 条`}
    </span>
    <button className="text-button" onClick={onUndo}>撤销</button>
  </div>
}

/** The one-time explanation at the top of a character's chat. */
export function MemoryIntro({ onClose }: { onClose(): void }) {
  return <div className="tuling-memory-intro" role="note">
    <span>TA 会记住你们聊过的事，可以在角色设置 → 记忆里查看、修改和关闭。</span>
    <button className="icon-button" title="知道了" aria-label="知道了" onClick={onClose}><X size={13}/></button>
  </div>
}
