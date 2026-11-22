import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Heart, Pencil, RotateCw } from 'lucide-react'
import { characterOutfits, visibleCharacterOutfits, type CharacterOutfit } from '../../../../packages/core/character-catalog.ts'
import { characterArt } from './character-art.ts'
import { WardrobeMotion, wardrobeAngle } from './wardrobe-motion.ts'
import { WardrobeScene } from './wardrobe-scene.ts'
import { wardrobeStyle } from './wardrobe-style.ts'
import './character-stage.css'

type Controls = { select(): void; replay(): void; pointer(x: number, y: number): void; layout(): void }
type StageState = { phase: 'loading' | 'ready' | 'error'; detail?: string }

export function CharacterStage({ outfit, drawerOpen, favorites, pending, onFavorite, ownerName = '图零零', onEdit }: { outfit: CharacterOutfit; drawerOpen: boolean; favorites: string[]; pending: boolean; onFavorite(id: string, favorite: boolean): void; /** R061: whose outfit it is; the user's own outfits use the same stage. */ ownerName?: string; onEdit?(): void }) {
  const stage = useRef<HTMLDivElement>(null), viewport = useRef<HTMLDivElement>(null)
  const selected = useRef(outfit); selected.current = outfit
  const expanded = useRef(drawerOpen); expanded.current = drawerOpen
  const controls = useRef<Controls | null>(null)
  const [shown, setShown] = useState(outfit), [state, setState] = useState<StageState>({ phase: 'loading' })
  const [revision, setRevision] = useState(0), [copied, setCopied] = useState(false)
  const [reduced, setReduced] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches)
  useLayoutEffect(() => {
    const host = viewport.current!, element = stage.current!, preference = matchMedia('(prefers-reduced-motion: reduce)')
    const motor = new WardrobeMotion(selected.current.id)
    motor.setDrawer(expanded.current, true)
    let scene: WardrobeScene | undefined, disposed = false, broken = false, initialized = false, inView = true
    let raf = 0, timer = 0, last = 0, request = 0, shownId = '', overlay = false, focused = document.hasFocus()
    setState({ phase: 'loading' }); setCopied(false)
    const stop = () => { cancelAnimationFrame(raf); clearTimeout(timer); raf = timer = last = 0 }
    const active = () => !broken && !disposed && !document.hidden && inView && !overlay && focused
    const fail = (error: unknown) => {
      if (disposed || broken || (error instanceof DOMException && error.name === 'AbortError')) return
      broken = true; stop()
      const detail = error instanceof Error ? error.message : '请重试三维预览'
      // Electron's console-message bridge persists this through the shared redacted DiagnosticLog.
      console.error('衣橱三维预览失败：' + detail)
      setState({ phase: 'error', detail })
    }
    const nearby = () => {
      // The neighbours in the list the selection belongs to: 图零零's collection, or the same owner's own outfits.
      const own = !visibleCharacterOutfits.some(item => item.id === selected.current.id)
      const list = own ? characterOutfits.filter(item => item.id.startsWith('custom-') && (item.owner || 'tuling') === (selected.current.owner || 'tuling')) : visibleCharacterOutfits
      const i = Math.max(0, list.findIndex(item => item.id === selected.current.id))
      return list.length ? [-1, 0, 1].map(offset => list[(i + offset + list.length) % list.length].id) : [selected.current.id]
    }
    const retain = () => scene?.cache.retain([...new Set([motor.visible, motor.desired, ...nearby()])])
    const paint = () => {
      if (!scene || broken || disposed || !scene.cache.peek(motor.visible)) return
      try {
        scene.show(motor.visible)
        if (shownId !== motor.visible) { shownId = motor.visible; setShown(characterOutfits.find(item => item.id === shownId)!) }
        retain()
        if (!document.hidden && inView) scene.render(motor.frame(element.clientWidth, !preference.matches && !overlay && focused))
        element.dataset.turning = String(motor.turning)
        element.dataset.rotation = String(wardrobeAngle(motor.motor.x))
        element.dataset.cameraDepth = String(motor.dolly.x)
        element.dataset.frames = String(scene.frames)
        element.dataset.cacheSize = String(scene.cache.size)
        element.dataset.gpuTextures = String(scene.renderer.info.memory.textures)
        element.dataset.renderMs = String(scene.lastRenderMs)
        element.dataset.breath = String(motor.frame(element.clientWidth, !preference.matches).person.breath)
        element.dataset.drawer = String(motor.drawer.x)
        element.dataset.palette = wardrobeStyle(characterOutfits.find(item => item.id === motor.visible)!).palette
        element.dataset.pattern = wardrobeStyle(characterOutfits.find(item => item.id === motor.visible)!).pattern
      } catch (error) { fail(error) }
    }
    const tick = (now: number) => {
      raf = 0
      if (!active()) { stop(); return }
      const moving = motor.advance(last ? (now - last) / 1000 : 1 / 60)
      last = now; paint()
      if (!preference.matches) {
        if (moving) wake()
        else timer = window.setTimeout(() => { timer = 0; tick(performance.now()) }, 1000 / 20)   // idle breathing is slow; 20 fps is plenty
      } else last = 0
    }
    const wake = () => { if (active() && !preference.matches) { clearTimeout(timer); timer = 0; if (!raf) raf = requestAnimationFrame(tick) } }
    const select = async () => {
      if (!scene || !initialized || broken || disposed) return
      const id = selected.current.id, ticket = ++request
      retain(); setState({ phase: 'loading' })
      try {
        await scene.cache.ensure(id)
        if (disposed || ticket !== request || broken) return
        if (!scene.outfit || preference.matches || !active()) { stop(); motor.settle(id) }
        else motor.select(id)
        paint(); if (broken) return
        setState({ phase: 'ready' })
        wake()
        for (const neighbour of nearby()) void scene.cache.ensure(neighbour).then(() => {
          if (!disposed && scene) { element.dataset.cacheSize = String(scene.cache.size); element.dataset.gpuTextures = String(scene.renderer.info.memory.textures) }
        }).catch(() => { /* Selected failures are retried and reported by select(). */ })
      } catch (error) { if (ticket === request) fail(error) }
    }
    const suspend = () => {
      if (!active() || preference.matches) { stop(); motor.settle(); paint() }
      else { paint(); wake() }
    }
    const reducedChange = () => { setReduced(preference.matches); suspend() }
    const contextLost = (event: Event) => {
      event.preventDefault(); fail(new Error('三维预览暂时中断，已显示静态形象。可重试恢复'))
      // Dispose while the old context is lost. Waiting until restoration would try deleting
      // stale WebGL objects in a new context. Our restoration listener still recreates the scene.
      scene?.dispose()
    }
    const contextRestored = () => { if (!disposed) setRevision(value => value + 1) }
    const focusChange = () => { focused = document.hasFocus(); suspend() }
    let resize: ResizeObserver | undefined, theme: MutationObserver | undefined, visibility: IntersectionObserver | undefined, dialogs: MutationObserver | undefined
    try {
      scene = new WardrobeScene(host)
      scene.canvas.addEventListener('webglcontextlost', contextLost)
      scene.canvas.addEventListener('webglcontextrestored', contextRestored)
      controls.current = {
        select: () => { void select() },
        replay: () => { if (!preference.matches && active() && scene?.cache.peek(selected.current.id)) { motor.select(selected.current.id, true); paint(); wake() } },
        pointer: (x, y) => { if (!preference.matches && !broken) { motor.pointer(x, y); wake() } },
        layout: () => { motor.setDrawer(expanded.current, preference.matches || !active()); paint(); wake() }
      }
      resize = new ResizeObserver(() => { if (!broken) { scene?.resize(); paint() } }); resize.observe(host)
      theme = new MutationObserver(() => { if (!broken) { scene?.updateTheme(); paint() } })
      theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
      visibility = new IntersectionObserver(entries => { inView = entries[0].isIntersecting; suspend() }); visibility.observe(host)
      dialogs = new MutationObserver(() => { const next = !!document.querySelector('dialog[open],[aria-modal="true"]'); if (next !== overlay) { overlay = next; suspend() } })
      dialogs.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['open', 'aria-modal'] })
      preference.addEventListener('change', reducedChange); document.addEventListener('visibilitychange', suspend)
      window.addEventListener('focus', focusChange); window.addEventListener('blur', focusChange)
      void scene.prepare().then(() => { if (!disposed && !broken) { initialized = true; void select() } }).catch(fail)
    } catch (error) { fail(error) }
    return () => {
      disposed = true; request++; stop(); controls.current = null
      resize?.disconnect(); theme?.disconnect(); visibility?.disconnect(); dialogs?.disconnect()
      preference.removeEventListener('change', reducedChange); document.removeEventListener('visibilitychange', suspend)
      window.removeEventListener('focus', focusChange); window.removeEventListener('blur', focusChange)
      scene?.canvas.removeEventListener('webglcontextlost', contextLost); scene?.canvas.removeEventListener('webglcontextrestored', contextRestored)
      scene?.dispose()
    }
  }, [revision])
  useEffect(() => { controls.current?.select() }, [outfit.id])
  useEffect(() => { controls.current?.layout() }, [drawerOpen])
  async function copyDiagnostics() {
    try {
      const reply = await window.too.request({ type: 'app.copy-diagnostics' })
      if (!reply.ok) throw new Error(reply.error)
      setCopied(true)
    } catch (error) { console.error('衣橱复制诊断失败：' + (error instanceof Error ? error.message : String(error))) }
  }
  return <section className="character-stage-room" aria-label="角色换装预览" data-wardrobe-palette={wardrobeStyle(shown).palette}>
    <div className="character-stage" ref={stage} data-outfit={shown.id} data-playback-rate="0.5" data-view="front" data-intensity="lively" data-engine="three" data-state={state.phase}
      onPointerMove={e => { if (e.pointerType === 'touch') return; const r = e.currentTarget.getBoundingClientRect(); controls.current?.pointer((e.clientX - r.left) / r.width - .5, (e.clientY - r.top) / r.height - .5) }}
      onPointerLeave={() => controls.current?.pointer(0, 0)}>
      <header className="character-stage-description"><span>{ownerName} · {shown.series}</span><div className="character-stage-heading"><h2 aria-live="polite">{shown.name}</h2><div className="character-stage-controls" onPointerMove={e => e.stopPropagation()}>
        <button className="character-stage-favorite text-button" aria-label="收藏当前装扮" title={favorites.includes(shown.id)?'取消收藏':'收藏装扮'} aria-pressed={favorites.includes(shown.id)} disabled={pending} onClick={()=>onFavorite(shown.id,!favorites.includes(shown.id))}><Heart size={14}/></button>
        {onEdit && <button className="text-button" aria-label="修改这套装扮" title="修改名称或删除" disabled={pending} onClick={onEdit}><Pencil size={14}/></button>}
        <button className="character-replay text-button" aria-label="重播换装动画" title="再转一下 · 0.5×" disabled={reduced || state.phase !== 'ready'} onClick={() => controls.current?.replay()}><RotateCw size={14}/></button>
      </div></div><p>{shown.description}</p></header>
      <div className="character-stage-viewport" ref={viewport} role="img" aria-label={`${ownerName} · ${shown.name}装扮全身形象，三维回转展示`}/>
      {state.phase === 'error' && <img className="character-stage-fallback" src={characterArt(outfit).pose} alt={`${ownerName} · ${outfit.name}静态形象`}/>}
      {state.phase === 'loading' && <div className="character-stage-caption" role="status">准备形象…</div>}
      {state.phase === 'error' && <div className="character-stage-notice" role="status"><span>{state.detail}</span><div><button className="text-button" onClick={() => setRevision(value => value + 1)}>重试预览</button><button className="text-button" onClick={() => void copyDiagnostics()}>{copied ? '已复制诊断' : '复制诊断'}</button></div></div>}
    </div>
  </section>
}
