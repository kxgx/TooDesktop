import { useEffect, useLayoutEffect, useState } from 'react'

export type Appearance = 'system' | 'light' | 'dark'
const storageKey = 'too-desktop.appearance.v1'
function readPreference(): Appearance {
  try { const value = localStorage.getItem(storageKey); if (value === 'light' || value === 'dark') return value } catch {}
  return 'system'
}

/**
 * Main window only: the layout was drawn for 1060–1600 px windows with fixed pixel type, which turned into
 * tiny text and wide empty margins on large screens. Scale the whole page with the window (CSS zoom keeps
 * every proportion; Chromium's standardized zoom keeps pointer and layout coordinates consistent).
 */
/** Only very wide windows grow a little (2560 px ≈ 1.1×, at most 1.15×); 1920 px and below stay at 1×. */
export function uiScaleFor(width: number) { return Math.min(1.15, Math.max(1, Math.round((1 + (width - 1920) / 6400) * 100) / 100)) }
function useUiScale(enabled: boolean) {
  const [scale, setScale] = useState(() => enabled ? uiScaleFor(window.innerWidth) : 1)
  useLayoutEffect(() => {
    if (!enabled) return
    const apply = () => { const next = uiScaleFor(window.innerWidth); document.documentElement.style.zoom = String(next); setScale(next) }
    apply()
    window.addEventListener('resize', apply)
    return () => window.removeEventListener('resize', apply)
  }, [enabled])
  return scale
}

/** scaleUi: only the main window scales with its size; desktop overlays keep their native geometry. */
export function useAppearance({ scaleUi = false }: { scaleUi?: boolean } = {}) {
  const [preference, setPreference] = useState<Appearance>(readPreference)
  const [query] = useState(() => window.matchMedia('(prefers-color-scheme: dark)'))
  const [systemDark, setSystemDark] = useState(query.matches)
  const resolved = preference === 'system' ? systemDark ? 'dark' : 'light' : preference
  useEffect(()=>{const changed=(e:StorageEvent)=>{if(e.key===storageKey)setPreference(readPreference())};window.addEventListener('storage',changed);return()=>window.removeEventListener('storage',changed)},[])
  // Desktop host windows use another browser profile, so the main window's choice arrives as an event.
  useEffect(()=>window.too.subscribe(event=>{if(event.type!=='appearance')return;setPreference(event.preference);try{localStorage.setItem(storageKey,event.preference)}catch{}}),[])
  useEffect(() => {
    const changed = (event: MediaQueryListEvent) => setSystemDark(event.matches)
    query.addEventListener('change', changed)
    return () => query.removeEventListener('change', changed)
  }, [query])
  const scale = useUiScale(scaleUi)
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = resolved
    document.documentElement.style.colorScheme = resolved
    const styles = getComputedStyle(document.documentElement)
    window.too.windowChrome({ background: styles.getPropertyValue('--shell').trim(), foreground: styles.getPropertyValue('--text').trim(), height: Math.round(44 * scale), appearance: preference })
  }, [resolved, scale, preference])
  function change(value: Appearance) {
    setPreference(value)
    try { localStorage.setItem(storageKey, value) } catch {}
  }
  return { preference, resolved, change }
}
