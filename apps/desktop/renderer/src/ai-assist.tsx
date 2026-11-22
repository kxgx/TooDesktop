import { useState } from 'react'
import { Sparkles, Undo2 } from 'lucide-react'
import './ai-assist.css'

/**
 * 说需求，AI 帮你写 (R039, user 11-21: 「所有设置人设的地方，都要有让用户直接输入需求，ai帮他写的地方」
 * 「并且应该是设置简单一点，用户一下能看懂」): one box for what the user wants in plain words and one button; the
 * result goes straight into the field below, which stays editable. It uses the chat model of the current way; when
 * there is none the line says so and offers 去设置.
 */
export function AiAssist({ placeholder, label = '说需求，AI 帮你写', onWrite, onUndo, disabled, className = '' }: {
  placeholder: string; label?: string; className?: string
  /** Write and fill the field; throw an Error with a sentence for the user when it cannot. */
  onWrite(need: string): Promise<void>
  /** Put back what was there before the last write (shown after a write). */
  onUndo?(): void
  disabled?: boolean
}) {
  const [need, setNeed] = useState(''), [busy, setBusy] = useState(false), [error, setError] = useState(''), [undo, setUndo] = useState(false)
  async function write() {
    if (!need.trim() || busy) return
    setBusy(true); setError('')
    try { await onWrite(need.trim()); setUndo(!!onUndo) }
    catch (e) { setError(e instanceof Error ? e.message : String(e)) }
    finally { setBusy(false) }
  }
  // No chat model yet (local model missing, no online connection): say where to set one up.
  const setup = /模型|Key|在线|连接/.test(error)
  return <div className={`ai-assist ${className}`}>
    <form onSubmit={e => { e.preventDefault(); void write() }} aria-label={label}>
      <Sparkles size={14} aria-hidden="true"/>
      <input value={need} maxLength={600} placeholder={placeholder} aria-label={label} disabled={disabled || busy} onChange={e => setNeed(e.target.value)}/>
      <button type="submit" className="primary" disabled={disabled || busy || !need.trim()}>{busy ? '正在写…' : 'AI 帮你写'}</button>
      {undo && !busy && <button type="button" className="text-button" onClick={() => { onUndo?.(); setUndo(false) }}><Undo2 size={13}/>撤销</button>}
    </form>
    {error && <p className="ai-assist-error" role="alert">{error}{setup && <button type="button" className="text-button" onClick={() => window.dispatchEvent(new CustomEvent('too:open-settings', { detail: 'companion' }))}>去设置</button>}</p>}
  </div>
}

/** A prompt written by the current chat model (tuling prompt-draft): the user's need goes in the chat messages only. */
export async function draftPrompt(kind: 'image' | 'video', need: string, current?: string) {
  const r = await window.too.tuling({ type: 'prompt-draft', kind, need, ...(current?.trim() ? { current: current.trim().slice(0, 4000) } : {}) })
  if (!r.ok) throw new Error(r.error)
  if (!r.draft) throw new Error('模型没有写出内容，请换个说法再试')
  return r.draft
}
