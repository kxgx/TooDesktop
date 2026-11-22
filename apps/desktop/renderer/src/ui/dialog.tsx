import { useEffect, useRef, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { X } from 'lucide-react'

export function Drawer({ title, children, onClose }: { title: string; children: ReactNode; onClose(): void }) {
  const panel = useRef<HTMLElement>(null)
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    panel.current?.querySelector<HTMLButtonElement>('button')?.focus()
    return () => previous?.focus()
  }, [])
  return <div className="health-backdrop" onClick={onClose}><section className="health-panel studio-drawer" role="dialog" aria-modal="true" aria-label={title} ref={panel} onClick={event => event.stopPropagation()} onKeyDown={event => {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onClose() }
    event.stopPropagation()
    if (event.key !== 'Tab') return
    const controls = [...event.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href]')].filter(element => element.getClientRects().length && !element.closest('select > button'))
    const first = controls[0], last = controls.at(-1)
    if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus() }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus() }
  }}><header className="health-heading"><strong>{title}</strong><button className="icon-button" aria-label={`关闭${title}`} onClick={onClose}><X size={16}/></button></header>{children}</section></div>
}

export function Modal({ title, children, onClose, className = '', dismissible = true }: { title: string; children: ReactNode; onClose(): void; className?: string; dismissible?: boolean }) {
  const dialog = useRef<HTMLDialogElement>(null), close = useRef(onClose)
  close.current = onClose
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    dialog.current?.showModal()
    return () => { dialog.current?.close(); if (previous?.isConnected) previous.focus() }
  }, [])
  return createPortal(<dialog ref={dialog} className={`studio-modal ${className}`} aria-label={title} onCancel={event => { event.preventDefault(); close.current() }} onKeyDown={event => event.stopPropagation()} onClick={event => { if (event.target === event.currentTarget) { const r = event.currentTarget.getBoundingClientRect(); if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) close.current() } }}>
    <header className="modal-heading"><div><span className="eyebrow">TooDesktop</span><h2>{title}</h2></div><button className="icon-button" disabled={!dismissible} aria-label={`关闭${title}`} onClick={onClose}><X size={17}/></button></header>{children}
  </dialog>, document.body)
}
