import { createElement, useId, type CSSProperties, type ComponentProps, type ReactNode } from 'react'
import { ChevronDown } from 'lucide-react'

/** A native select: keyboard, form value and change events stay browser-owned. */
export function Select({ children, className = '', style, leadingIcon, onPointerDown, onKeyDown, onKeyUp, ...props }: ComponentProps<'select'> & { leadingIcon?: ReactNode }) {
  const anchor = `--select-${useId().replaceAll(':', '')}`
  const enhanced = CSS.supports('appearance: base-select')
  function positionPicker(element: HTMLSelectElement) {
    const box = element.getBoundingClientRect(), above = box.top - 12, below = innerHeight - box.bottom - 12
    const desired = Math.min(300, element.options.length * 32 + 10), up = below < desired && above > below
    element.dataset.openUp = String(up)
    const menuWidth = Math.max(320, box.width)
    const alignEnd = innerWidth - box.left - 12 < menuWidth && box.right > innerWidth - box.left
    element.dataset.alignEnd = String(alignEnd)
    element.style.setProperty('--select-menu-width', `${Math.max(0, (alignEnd ? box.right : innerWidth - box.left) - 12)}px`)
    element.style.setProperty('--select-menu-height', `${Math.max(48, Math.min(300, up ? above : below))}px`)
  }
  return <select {...props} className={`ui-select ${className}`} style={{ ...style, anchorName: anchor, '--select-anchor': anchor } as CSSProperties} onKeyDown={event => {
    if (!event.currentTarget.matches(':open')) positionPicker(event.currentTarget)
    // Options are focused elements in a customizable picker; canvas shortcuts must not consume their arrows.
    if (event.key !== 'Tab' && !(event.key === 'Escape' && !event.currentTarget.matches(':open'))) event.stopPropagation()
    onKeyDown?.(event)
  }} onKeyUp={event => { event.stopPropagation(); onKeyUp?.(event) }} onPointerDown={event => {
    positionPicker(event.currentTarget)
    onPointerDown?.(event)
  }}>
    {enhanced && createElement('button', { type: 'button', className: 'ui-select-trigger' }, leadingIcon && <span className="ui-select-leading" aria-hidden="true">{leadingIcon}</span>, createElement('selectedcontent'), <ChevronDown className="ui-select-chevron" size={12} aria-hidden="true"/>)}
    {children}
  </select>
}
