import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { CircleHelp, RotateCcw } from 'lucide-react'
import { markTourSeen, placeBubble, resetTours, seenTours, tourById, tours, type Tour, type TourTarget } from './tour-steps.ts'
import './guided-tour.css'

/**
 * 导览层（R042）：一圈框落在要讲的那块界面上，旁边一句话，「下一步 / 跳过」。
 * - 每页第一次打开时自动走一遍（tour-steps.ts 里的一段），走完或跳过都记下，不再自动出。
 * - 框外压暗、点不动；框里照常能点，点了就往下走。act: 'click' 的那一步必须亲手点一下才往下走。
 * - 跟着窗口大小、滚动、主窗口缩放走；窗口里弹出对话框、任务中心盖住页面时先让开，关掉再回来。
 * - 只读界面、不改界面：不往各页组件里加状态，各页照常工作。
 * 顶栏的问号（TourButton）重看当前页这一段；设置 → 关于与诊断 的「重新看导览」清掉看过的记录。
 */
type Running = { tour: Tour; index: number }
type Box = { x: number; y: number; w: number; h: number }
const pad = 6
/** 自动检查（smoke、各种 check）带 tours=off：导览不自己出来挡住它们。 */
const autoStart = new URLSearchParams(location.search).get('tours') !== 'off'

/** 看得见、点得到的那一个（不在 inert 里，不是 0 大小）。 */
function visible(el: Element) {
  if (el.closest('[inert]')) return false
  const r = el.getBoundingClientRect()
  return r.width > 1 && r.height > 1
}
function find(target: TourTarget) {
  const hits = [...document.querySelectorAll(target.selector)].filter(el => visible(el) && (!target.text || (el.textContent ?? '').includes(target.text)))
  return target.all ? hits : hits.slice(0, 1)
}
type Step = Tour['steps'][number]
const resolve = (target: Step['target']) => (Array.isArray(target) ? target : [target]).flatMap(find)
/** 这一步现在框什么、说什么：主要的不在就用 instead。 */
function shownStep(step: Step) {
  const main = resolve(step.target)
  if (main.length || !step.instead) return { els: main, say: step.say }
  return { els: resolve(step.instead.target), say: step.instead.say }
}
const targetsOf = (step: Step) => shownStep(step).els
/** 页面上另外开着的对话框（不是导览自己，也不是这一段导览讲的那个页面，比如创建角色向导本身就是对话框）：这时导览先让开。 */
function dialogOpen(page?: Element) {
  return [...document.querySelectorAll('dialog[open], [role="dialog"][aria-modal="true"], [role="alertdialog"], .health-backdrop')]
    .some(el => !el.closest('.guided-tour') && !(page && (el === page || el.contains(page))))
}
function rootOf(tour: Tour) {
  const root = [...document.querySelectorAll(tour.root)].find(el => { const r = el.getBoundingClientRect(); return r.width > 1 && r.height > 1 })
  return root && (!tour.when || tour.when(root)) ? root : undefined
}
/** 现在这一页该讲哪一段（没有就 undefined）。 */
function currentTour() { return tours.find(t => t.steps.length && rootOf(t)) }

function announce(id: string | undefined) { window.dispatchEvent(new CustomEvent('too:tour-available', { detail: id ?? null })) }

export function GuidedTours() {
  const [running, setRunning] = useState<Running>()
  const [hidden, setHidden] = useState(true), [shownSay, setSay] = useState('')
  const live = useRef<Running | undefined>(undefined); live.current = running
  const root = useRef<HTMLDivElement>(null), probe = useRef<HTMLDivElement>(null), bubble = useRef<HTMLElement>(null), ring = useRef<HTMLDivElement>(null)
  const shades = useRef<(HTMLDivElement | null)[]>([])
  const missingSince = useRef(0), shownIndex = useRef(-1)

  function finish(seen = true) { const r = live.current; if (r && seen) markTourSeen(r.tour.id); live.current = undefined; setRunning(undefined); setHidden(true) }
  function advance() {
    const r = live.current; if (!r) return
    missingSince.current = 0
    if (r.index + 1 >= r.tour.steps.length) { finish(); return }
    const next = { tour: r.tour, index: r.index + 1 }; live.current = next; setRunning(next)
  }
  function start(tour: Tour) { missingSince.current = 0; shownIndex.current = -1; const next = { tour, index: 0 }; live.current = next; setRunning(next) }

  // 没在讲的时候：看看来到了哪一页，第一次来就开始；同时告诉顶栏的问号这一页有没有导览。
  useEffect(() => {
    let last: string | undefined | null = null, candidate = '', since = 0
    const tick = () => {
      if (live.current) return
      const found = currentTour(), tour = found && !dialogOpen(rootOf(found)) ? found : undefined
      if (tour?.id !== last) { last = tour?.id; announce(tour?.id) }
      if (!tour || !autoStart || seenTours().has(tour.id)) { candidate = ''; return }
      // 页面刚出来时等它站稳（约 1 秒）再开始。
      if (candidate !== tour.id) { candidate = tour.id; since = Date.now(); return }
      if (Date.now() - since >= 900) { candidate = ''; start(tour) }
    }
    const command = (e: Event) => {
      const what = (e as CustomEvent<string>).detail
      if (what === 'ping') { last = null; return }
      if (what === 'reset') { if (live.current) finish(); resetTours(); last = null; return }
      if (what === 'current') { const tour = live.current?.tour ?? currentTour(); if (tour) start(tour); return }
      const tour = tourById(what); if (tour) start(tour)
    }
    const timer = setInterval(tick, 300)
    window.addEventListener('too:tour', command)
    return () => { clearInterval(timer); window.removeEventListener('too:tour', command) }
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // 在讲的时候：每一小会儿重新量一次要框的东西（窗口变了、页面滚了、东西动了都跟着走）。
  useEffect(() => {
    if (!running) return
    const step = running.tour.steps[running.index]
    if (shownIndex.current !== running.index) {
      shownIndex.current = running.index
      const first = targetsOf(step)[0]
      if (first) first.scrollIntoView({ block: 'nearest', inline: 'nearest' })
      // 第一步把焦点放到导览上（键盘也能用）；之后不抢焦点，免得打断用户刚点进去的输入框。
      if (running.index === 0) requestAnimationFrame(() => bubble.current?.focus({ preventScroll: true }))
    }
    const layout = () => {
      const r = live.current; if (!r || r.tour !== running.tour || r.index !== running.index) return
      const pageRoot = rootOf(r.tour)
      // 用户去了别的页：看到第二步以后才算看过；第一步就走开（一闪而过）的，下次来还会出。
      if (!pageRoot) { finish(r.index > 0); return }
      if (dialogOpen(pageRoot) || pageRoot.closest('[inert]')) { missingSince.current = 0; setHidden(true); return }
      const shown = shownStep(step), els = shown.els
      setSay(shown.say)
      if (!els.length) {                                                     // 这一步要框的东西不在（比如这个角色没有这个分区）：等一下，还没有就跳过
        setHidden(true)
        if (!missingSince.current) missingSince.current = Date.now()
        else if (Date.now() - missingSince.current > 800) advance()
        return
      }
      missingSince.current = 0
      const overlay = root.current, b = bubble.current
      if (!overlay || !b || !ring.current || !probe.current) { setHidden(false); return }
      // 主窗口整体缩放（appearance.ts）：量到的是屏幕上的位置，写样式前换回 CSS 像素。
      const k = probe.current.getBoundingClientRect().left / 100 || 1
      const W = overlay.offsetWidth, H = overlay.offsetHeight
      const box = els.map(el => el.getBoundingClientRect()).reduce<Box | undefined>((u, q) => {
        const x = q.left / k, y = q.top / k, w = q.width / k, h = q.height / k
        if (!u) return { x, y, w, h }
        const x0 = Math.min(u.x, x), y0 = Math.min(u.y, y)
        return { x: x0, y: y0, w: Math.max(u.x + u.w, x + w) - x0, h: Math.max(u.y + u.h, y + h) - y0 }
      }, undefined)!
      const x0 = Math.max(0, box.x - pad), y0 = Math.max(0, box.y - pad), x1 = Math.min(W, box.x + box.w + pad), y1 = Math.min(H, box.y + box.h + pad)
      const [t, bo, l, ri] = shades.current
      const px = (v: number) => `${Math.round(v)}px`
      if (t) Object.assign(t.style, { left: '0', top: '0', width: '100%', height: px(y0) })
      if (bo) Object.assign(bo.style, { left: '0', top: px(y1), width: '100%', height: px(Math.max(0, H - y1)) })
      if (l) Object.assign(l.style, { left: '0', top: px(y0), width: px(x0), height: px(Math.max(0, y1 - y0)) })
      if (ri) Object.assign(ri.style, { left: px(x1), top: px(y0), width: px(Math.max(0, W - x1)), height: px(Math.max(0, y1 - y0)) })
      Object.assign(ring.current.style, { left: px(x0), top: px(y0), width: px(x1 - x0), height: px(y1 - y0) })
      // 说明放在框的旁边，不压住框（位置算法在 tour-steps.ts，有单测）。
      const spot = placeBubble({ x0, y0, x1, y1 }, { w: b.offsetWidth, h: b.offsetHeight }, { w: W, h: H }, step.side)
      Object.assign(b.style, { left: px(spot.x), top: px(spot.y) })
      setHidden(false)
    }
    layout()
    const timer = setInterval(layout, 120)
    window.addEventListener('resize', layout)
    // 框里点了一下：这一步就算做到了（点击先交给页面处理，再往下走）。
    const click = (e: MouseEvent) => {
      const r = live.current; if (!r || r.tour !== running.tour || r.index !== running.index) return
      const target = e.target instanceof Element ? e.target : null
      if (!target || target.closest('.guided-tour')) return
      if (targetsOf(step).some(el => el.contains(target))) setTimeout(advance, 180)
    }
    // Esc 关掉导览（先于页面自己的 Esc 处理，免得顺手收起了衣橱之类）。
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape' && !dialogOpen(rootOf(running.tour))) { e.preventDefault(); e.stopPropagation(); finish() } }
    document.addEventListener('click', click, true)
    window.addEventListener('keydown', key, true)
    return () => { clearInterval(timer); window.removeEventListener('resize', layout); document.removeEventListener('click', click, true); window.removeEventListener('keydown', key, true) }
  }, [running]) // eslint-disable-line react-hooks/exhaustive-deps

  if (!running) return null
  const step = running.tour.steps[running.index], total = running.tour.steps.length, last = running.index === total - 1
  const say = shownSay && (shownSay === step.say || shownSay === step.instead?.say) ? shownSay : step.say
  return createPortal(<div ref={root} className="guided-tour" data-hidden={hidden} data-act={step.act === 'click'}>
    <div ref={probe} className="guided-tour-probe" aria-hidden="true"/>
    {[0, 1, 2, 3].map(i => <div key={i} ref={el => { shades.current[i] = el }} className="guided-tour-shade" onClick={e => e.stopPropagation()}/>)}
    <div ref={ring} className="guided-tour-ring" aria-hidden="true"/>
    <section ref={bubble} className="guided-tour-bubble" role="dialog" aria-label={`${running.tour.name}导览`} aria-live="polite" tabIndex={-1}
      onKeyDown={e => { if (e.key === 'Enter' && !step.act && e.target === e.currentTarget) { e.preventDefault(); advance() } }}>
      <p>{say}</p>
      <footer>
        <span className="guided-tour-count">{running.index + 1} / {total}</span>
        <button className="text-button" onClick={() => finish()}>{last ? '关闭' : '跳过'}</button>
        {step.act === 'click'
          ? <span className="guided-tour-wait">点一下框里的地方</span>
          : <button className="primary" onClick={advance}>{last ? '知道了' : '下一步'}</button>}
      </footer>
    </section>
  </div>, document.body)
}

/** 顶栏右上角的问号：重看当前页的导览；这一页没有导览就不显示。 */
export function TourButton() {
  const [available, setAvailable] = useState<string | null>(null)
  useEffect(() => {
    const take = (e: Event) => setAvailable((e as CustomEvent<string | null>).detail)
    window.addEventListener('too:tour-available', take)
    window.dispatchEvent(new CustomEvent('too:tour', { detail: 'ping' }))
    return () => window.removeEventListener('too:tour-available', take)
  }, [])
  if (!available) return null
  const name = tourById(available)?.name ?? ''
  return <button className="icon-button tour-replay" aria-label={`看「${name}」的导览`} title={`看「${name}」的导览`} onClick={() => window.dispatchEvent(new CustomEvent('too:tour', { detail: 'current' }))}><CircleHelp size={15}/></button>
}

/** 设置 → 关于与诊断：清掉看过的记录，每页第一次打开时重新带一遍。 */
export function TourSettingsCard() {
  const [done, setDone] = useState(false)
  return <div className="settings-card">
    <h3>使用导览</h3>
    <p className="settings-note">每页第一次打开时，会带你认一遍那一页怎么用。想再看一遍，点下面的按钮，或者点右上角的问号。</p>
    <div className="settings-actions">
      <button onClick={() => { window.dispatchEvent(new CustomEvent('too:tour', { detail: 'reset' })); setDone(true) }}><RotateCcw size={14}/>重新看导览</button>
      {done && <span className="settings-note" role="status">好了，各页会重新带你看一遍。</span>}
    </div>
  </div>
}
