import { useEffect, useRef, useState } from 'react'

const storageKey = 'too-desktop.editor-layout.v2'
export function useEditorLayout() {
  const [height, setHeight] = useState(window.innerHeight)
  const [preferred, setPreferred] = useState<number | undefined>(() => {
    try { const n = Number(localStorage.getItem(storageKey)); return Number.isFinite(n) && n >= 200 && n <= 4000 ? n : undefined } catch { return undefined }
  })
  const panelDrag = useRef<{ y: number; size: number } | undefined>(undefined)
  useEffect(() => { const resize = () => setHeight(window.innerHeight); window.addEventListener('resize', resize); return () => window.removeEventListener('resize', resize) }, [])
  const max = Math.max(200, Math.round((height - 68) * .55))
  const initial = height <= 760 ? 240 : height <= 940 ? 280 : Math.round((height - 68) / 3)
  const timelineSize = Math.max(200, Math.min(max, preferred ?? initial))
  function setTimelineSize(value: number) {
    const n = Math.max(200, Math.min(max, value)); setPreferred(n)
    try { localStorage.setItem(storageKey, String(n)) } catch { /* Session layout still works. */ }
  }
  return { timelineSize, setTimelineSize, panelDrag, max }
}
