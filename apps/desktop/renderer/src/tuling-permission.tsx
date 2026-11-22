import { useEffect, useRef, useState } from 'react'
import { Check, ChevronDown, MessageCircle, ShieldAlert, ShieldCheck, Sparkles, Zap } from 'lucide-react'
import { tulingPermissions, type TulingSettings, type TulingState } from '../../../../packages/contracts/tuling.ts'
import { Modal } from './ui/dialog.tsx'
import './tuling-permission.css'

type Permission = TulingSettings['permission']
const icons = { chat: MessageCircle, confirm: ShieldCheck, full: Zap } satisfies Record<Permission, unknown>

/** Save a new permission level; 全部权限 only after the user agreed in the dialog. */
export async function setPermission(settings: TulingSettings, permission: Permission) {
  return window.too.tuling({ type: 'configure', settings: { ...settings, permission } })
}

/** 全部权限, in 图零零's words: she will act without asking, so the user ticks that they understand first. */
export function FullPermissionDialog({ onCancel, onConfirm, name = '图零零' }: { onCancel(): void; onConfirm(): void; /** Whose permission (R027: each character has her own). */ name?: string }) {
  const [agreed, setAgreed] = useState(false)
  return <Modal title={`让${name}放手做？`} className="tuling-full-dialog" onClose={onCancel}>
    <div className="tuling-full-body">
    <p className="tuling-full-warn"><ShieldAlert size={16}/><span>打开后，{name}会直接帮你换壁纸、开游戏、读写文件和运行命令，不再一件件先问你。改错的文件和命令可能没法撤回，只在你信任 TA 要做的事时打开。</span></p>
    <label className="tuling-full-agree"><input type="checkbox" checked={agreed} onChange={e => setAgreed(e.target.checked)}/>我已了解风险，并愿意继续</label>
    </div>
    <footer className="modal-actions"><span/>
      <button onClick={onCancel}>取消</button>
      <button className="primary" disabled={!agreed} onClick={onConfirm}><Zap size={14}/>确定放手做</button>
    </footer>
  </Modal>
}

/** The chat header pill: how much she may do, with a small menu to change it. */
export function PermissionSwitch({ settings, onSaved }: { settings: TulingSettings; onSaved(state: TulingState): void }) {
  const [open, setOpen] = useState(false), [asking, setAsking] = useState(false), root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const away = (e: PointerEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false) }
    document.addEventListener('pointerdown', away); document.addEventListener('keydown', esc)
    return () => { document.removeEventListener('pointerdown', away); document.removeEventListener('keydown', esc) }
  }, [open])
  // The bundled local model only chats: the other two need an online model.
  const local = settings.mode === 'local'
  const current = tulingPermissions.find(p => p.id === (local ? 'chat' : settings.permission))!, Icon = icons[current.id]
  async function choose(id: Permission) {
    setOpen(false)
    if (id === settings.permission || local && id !== 'chat') return
    if (id === 'full') { setAsking(true); return }
    const r = await setPermission(settings, id); if (r.ok) onSaved(r.state)
  }
  return <div className="tuling-permission" ref={root}>
    <button className={`tuling-permission-button ${current.id}`} aria-haspopup="menu" aria-expanded={open} title="TA 能做多少事" onClick={() => setOpen(v => !v)}><Icon size={13}/>{current.name}<ChevronDown size={12}/></button>
    {open && <div className="tuling-permission-menu" role="menu" aria-label="操作权限">
      {tulingPermissions.map(p => { const I = icons[p.id]; return <button key={p.id} role="menuitemradio" aria-checked={p.id === current.id} className={p.id === current.id ? 'active' : ''} disabled={local && p.id !== 'chat'} onClick={() => void choose(p.id)}>
        <I size={16}/><span><strong>{p.name}</strong><small>{local && p.id !== 'chat' ? '本地模型带不动，在设置里改用在线模型就能用' : p.hint}</small></span>{p.id === current.id && <Check size={14}/>}
      </button> })}
    </div>}
    {asking && <FullPermissionDialog onCancel={() => setAsking(false)} onConfirm={() => { setAsking(false); void setPermission(settings, 'full').then(r => { if (r.ok) onSaved(r.state) }) }}/>}
  </div>
}

/** 需要确认: what she wants to do right now, asked in her voice with 好的 / 不要. */
export function ConfirmCard({ confirm }: { confirm: NonNullable<TulingState['confirm']> }) {
  const answer = (allow: boolean) => void window.too.tuling({ type: 'confirm', id: confirm.id, allow })
  return <div className="tuling-confirm" role="alertdialog" aria-label="TA 想先问问你">
    <Sparkles size={16}/>
    <div><strong>可以让我{confirm.label}吗？</strong>{confirm.summary && <small>{confirm.summary}</small>}</div>
    <button onClick={() => answer(false)}>不要</button>
    <button className="primary" onClick={() => answer(true)}>好的</button>
  </div>
}
