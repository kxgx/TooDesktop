import { useEffect, useRef, useLayoutEffect, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ChevronDown, Ellipsis } from 'lucide-react'

export function HeaderMore({ children, label = '更多页面操作', compact = false }: { children: ReactNode; label?: string; compact?: boolean }) {
  const [position,setPosition]=useState<{left:number;top:number}>()
  const [open, setOpen] = useState(false), root = useRef<HTMLDivElement>(null), trigger = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    if (!open) return
    if(compact){const b=trigger.current!.getBoundingClientRect(),m=root.current!.querySelector<HTMLElement>('[role=menu]')!;setPosition({left:Math.max(8,Math.min(b.right-184,innerWidth-192)),top:Math.max(52,Math.min(b.bottom+4,innerHeight-m.offsetHeight-32))})}
    root.current?.querySelector<HTMLButtonElement>('[role="menu"] button:not(:disabled)')?.focus()
    const outside = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false) }
    window.addEventListener('pointerdown', outside)
    return () => window.removeEventListener('pointerdown', outside)
  }, [open])
  return <div className={`header-more ${compact ? 'compact' : ''}`} ref={root} onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget as Node)) setOpen(false) }}><button ref={trigger} title={label} aria-label={label} aria-expanded={open} aria-haspopup="menu" onClick={() => setOpen(!open)}>{compact ? <Ellipsis size={15}/> : <>更多<ChevronDown size={12}/></>}</button>{open && <div className="header-more-menu" style={compact?{position:'fixed',left:position?.left,top:position?.top,transform:'none'}:undefined} role="menu" aria-label={label} onClick={event => { if ((event.target as Element).closest('button:not(:disabled)')) setOpen(false) }} onKeyDown={event => {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); setOpen(false); trigger.current?.focus() }
    if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) { event.preventDefault(); event.stopPropagation(); const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')], index = items.indexOf(document.activeElement as HTMLButtonElement); items[event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : (index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus() }
  }}>{children}</div>}</div>
}

/** Page-owned commands share the shell's fixed title bar; no second toolbar. */
export function WorkspaceHeader({ title, actions, active = true }: { title: ReactNode; actions: ReactNode; active?: boolean }) {
  const [slots, setSlots] = useState<{ title: HTMLElement; actions: HTMLElement }>()
  useLayoutEffect(() => {
    const title = document.getElementById('workspace-title'), actions = document.getElementById('workspace-actions')
    if (title && actions) setSlots({ title, actions })
  }, [])
  return active && slots ? <>{createPortal(title, slots.title)}{createPortal(actions, slots.actions)}</> : null
}
