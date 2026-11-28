// 采集 Electron 原版「演出工作室 · 编辑器（时间线）」参考截图 + 全量 DOM 几何。
//
// 前置（原生 125% 实例，避免 DevTools 视口仿真在 Electron 上截屏挂死）：
//   $env:TOO_DATA_DIR="<repo>\apps\desktop-egui\out\show-editor-ref-data"   # 独立数据目录
//   $env:ELECTRON_RUN_AS_NODE=$null                                          # 必须清掉
//   electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9341 "<repo>"
//   pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>               # 客户区 2000×1250 物理
// 然后：node tools/capture-reference-show-editor.mjs
//
// 无现成演出项目（开源仓库不含内置视频）：通过 UI「新建演出」创建空白草稿进入编辑器，
// 参考图即该真实状态（空时间线 + 空预览 + 动作库 + 动作属性面板）。
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9341'
const sleep = ms => new Promise(r => setTimeout(r, ms))

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
}
if (!page) { console.error('找不到 TooDesktop 主窗口'); process.exit(1) }
page.setDefaultTimeout(25000)
const cdp = await page.context().newCDPSession(page)

async function dismissTour(where) {
  for (let i = 0; i < 5; i++) {
    const state = await page.evaluate(() => {
      const root = document.querySelector('.guided-tour')
      if (!root || root.dataset.hidden === 'true') return 'none'
      const btn = [...root.querySelectorAll('.guided-tour-bubble button')].find(b => /跳过|关闭/.test(b.innerText))
      if (btn) { btn.click(); return 'clicked:' + btn.innerText }
      return root.querySelector('.guided-tour-bubble') ? 'no-button' : 'none'
    })
    if (state === 'none') return
    console.log(`导览气泡(${where}):`, state)
    await page.keyboard.press('Escape').catch(() => {})
    await sleep(350)
  }
}

await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
await sleep(400)

// 首次启动向导（独立数据目录）：跳过，保留默认配置（不下载模型）
if (await page.locator('.setup-wizard').count()) {
  await page.getByRole('button', { name: '跳过，稍后设置' }).click()
  await page.locator('.app-shell').waitFor({ timeout: 25000 })
  await sleep(800)
  console.log('setup wizard skipped')
}
await dismissTour('初始')

// 深色主题（参考图为深色）
const theme = await page.evaluate(() => document.documentElement.dataset.theme || '')
if (theme !== 'dark') {
  const control = page.locator('select[aria-label="界面主题"]')
  if (await control.count()) {
    await control.selectOption('dark')
    await sleep(600)
  }
}
console.log('theme ->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
await dismissTour('切主题后')

// 视口必须是 1600×1000 CSS @1.25（原生 force-device-scale-factor）
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', JSON.stringify(vp))
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25'); process.exit(1)
}

// ---- 清理旧草稿（可重复采集：名字计数与最近编辑列表保持稳定）----
await page.reload({ waitUntil: 'domcontentloaded' })
await page.locator('.app-shell').waitFor({ timeout: 25000 })
await sleep(900)
await dismissTour('重载后')
await page.evaluate(async () => {
  localStorage.removeItem('too-desktop.editor-layout.v2')
  const reply = await window.too.request({ type: 'snapshot' })
  if (reply.ok) for (const record of reply.data.drafts) await window.too.request({ type: 'draft.delete', id: record.spec.id })
})
await sleep(500)

// ---- 导航：演出工作室 → 新建演出 → 编辑器 ----
await page.locator('.studio-sidebar .nav-item[title="演出工作室"]').click()
await page.locator('.events-page').waitFor({ timeout: 20000 })
await dismissTour('演出工作室')
await sleep(500)
await page.locator('.events-page').getByRole('button', { name: /新建演出/ }).first().click()
await page.locator('.new-event-dialog').waitFor({ timeout: 10000 })
await sleep(250)
await page.locator('.new-event-dialog button[type="submit"]').click()
await page.locator('.sequence-editor').waitFor({ timeout: 20000 })
await sleep(1200)
await dismissTour('编辑器')
// 等桌面布局（图标/任务栏快照）与字体稳定；空草稿没有视频，预览区为棋盘格 + 暂无视频
await page.evaluate(() => document.fonts.ready.then(() => true))
for (let i = 0; i < 40; i++) {
  const ok = await page.evaluate(() => !!document.querySelector('.preview-icon-viewport') || !!document.querySelector('.stage-note'))
  if (ok) break
  await sleep(150)
}
await sleep(2500)
// 清焦点（新建对话框关闭后焦点可能残留在 body 上；点击非交互区域）
await page.mouse.click(800, 500)
await sleep(400)

// ---- 环境错误如实留证：本机没有原生桌面交互运行器（desktop.layout 失败）----
await page.screenshot({ path: `${repo}/apps/desktop-egui/out/show-editor-real-error.png`, scale: 'device' })

// ---- 合成参考：只把「环境错误」替换成设计文案（不改任何几何）----
// .sequence-status 是 position:absolute 的错误浮层，移除不引起回流；
// .stage-note 的错误文案换成 ui-spec 的正常态「仅预览 · 不操作真实桌面」。
await page.evaluate(() => {
  document.querySelector('.sequence-status')?.remove()
  const note = document.querySelector('.stage-note')
  if (note) {
    note.classList.remove('error')
    note.removeAttribute('role')
    note.textContent = '仅预览 · 不操作真实桌面'
  }
})
await sleep(300)

const state = await page.evaluate(() => ({
  page: document.querySelector('.sequence-editor') ? 'editor' : 'other',
  theme: document.documentElement.dataset.theme,
  name: document.querySelector('[aria-label="演出名称"]')?.value,
  actions: document.querySelectorAll('.sequence-clip').length,
  tracks: [...document.querySelectorAll('[data-track-id]')].map(e => e.dataset.trackId),
  reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
  icons: document.querySelectorAll('.desktop-icon-sprite').length,
  taskbars: document.querySelectorAll('.preview-taskbar').length,
  w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
}))
console.log('state:', JSON.stringify(state))
if (state.page !== 'editor' || state.theme !== 'dark') { console.error('状态不符，中止'); process.exit(2) }

// ---- 全量几何/文本/SVG/图片 ----
const dump = await page.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 80)
  const pa = el => { const out = []; for (let e = el; e && out.length < 6; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 40)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'zIndex', 'objectFit', 'objectPosition', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns', 'fontVariantNumeric', 'borderLeftStyle', 'backgroundSize', 'backgroundPosition']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }

  const els = []
  for (const el of document.querySelectorAll('.app-shell *')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'title', 'br'].includes(tag)) continue
    const r = el.getBoundingClientRect()
    if (r.width < 0.5 || r.height < 0.5) continue
    const cs = getComputedStyle(el)
    const bg = cs.backgroundColor
    const hasBg = bg && bg !== 'rgba(0, 0, 0, 0)' && bg !== 'transparent'
    const hasBorder = ['Top', 'Right', 'Bottom', 'Left'].some(s => parseFloat(cs['border' + s + 'Width']) > 0 && cs['border' + s + 'Style'] !== 'none')
    const hasBgImage = cs.backgroundImage && cs.backgroundImage !== 'none'
    const direct = [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())
    const isInput = ['input', 'select', 'textarea', 'button'].includes(tag)
    if (!hasBg && !hasBorder && !hasBgImage && !direct && !isInput) continue
    els.push({ tag, cls: cls(el), chain: pa(el), rect: R(el), style: style(el), bg, hasBgImage, text: (el.innerText || '').trim().slice(0, 120) })
  }

  const texts = []
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
  for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
    const t = tn.textContent.replace(/\s+/g, ' ').trim()
    if (!t) continue
    const p = tn.parentElement
    if (!p || p.closest('svg')) continue
    const r = p.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(p)
    const range = document.createRange(); range.selectNodeContents(tn)
    const lines = [...range.getClientRects()].map(b => ({ x: +b.x.toFixed(3), y: +b.y.toFixed(3), w: +b.width.toFixed(3), h: +b.height.toFixed(3) }))
    texts.push({ text: t.slice(0, 200), parent: cls(p), chain: pa(p), rect: R(p), lines, fontSize: cs.fontSize, fontWeight: cs.fontWeight, color: cs.color, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, textAlign: cs.textAlign, fontFamily: cs.fontFamily })
  }

  const svgs = []
  for (const s of document.querySelectorAll('.app-shell svg')) {
    const r = s.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(s)
    svgs.push({ cls: s.getAttribute('class'), chain: pa(s), rect: R(s), color: cs.color, width: cs.width, height: cs.height, strokeWidth: cs.strokeWidth, outer: s.outerHTML.slice(0, 900) })
  }

  const imgs = []
  for (const i of document.querySelectorAll('.app-shell img')) {
    const r = i.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(i)
    imgs.push({ chain: pa(i), rect: R(i), src: i.currentSrc.startsWith('data:') ? i.currentSrc.slice(0, 120) : i.currentSrc.slice(-160), naturalW: i.naturalWidth, naturalH: i.naturalHeight, objectFit: cs.objectFit, objectPosition: cs.objectPosition, opacity: cs.opacity })
  }

  const custom = {}
  const root = document.querySelector('.sequence-editor') || document.documentElement
  const csr = getComputedStyle(root)
  for (const p of ['--editor-panel-header', '--editor-panel-footer', '--editor-control', '--editor-control-line', '--preview-checker-a', '--preview-checker-b', '--preview-bg', '--panel', '--field', '--canvas', '--shell', '--line', '--line-strong', '--pink', '--blue', '--blue-text', '--accent-wash', '--accent-text', '--accent-line', '--accent-ink', '--text', '--text-muted', '--text-secondary', '--hover', '--warning', '--region-wash', '--track-marker', '--track-window-bg', '--track-window-line', '--track-window-text', '--track-icon-bg', '--track-icon-line', '--track-icon-text', '--track-motion-bg', '--track-motion-line', '--track-motion-text', '--track-motion-grip', '--selected-outline', '--grid']) custom[p] = csr.getPropertyValue(p).trim()

  const shellRects = Object.fromEntries(['.app-shell', '.appbar', '.studio-sidebar', '.studio-secondary', '.studio-sidebar-bottom', '.workspace', '.sequence-editor', '.sequence-workspace', '.sequence-library', '.library-tabs', '.library-content', '.sequence-preview', '.preview-heading', '.range-context', '.stage-container', '.sequence-stage', '.sequence-preview-controls', '.stage-note', '.sequence-inspector', '.panel-title', '.inspector-content', '.panel-resizer', '.sequence-timeline', '.sequence-timeline-heading', '.track-scroll', '.track-content', '.track-labels', '.track-lanes', '.sequence-ruler', '.timeline-help', '.app-footer', '.no-preview', '.starter-card', '.selected-actions', '.inspector-fields', '.inspector-group', '.action-tool-grid', '.action-categories', '.sequence-end', '.track-drop-new', '.sequence-playhead', '.track-label'].map(sel => { const el = document.querySelector(sel); return [sel, el ? R(el) : null] }))

  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    shellRects,
    custom,
    els,
    texts,
    svgs,
    imgs,
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/show-editor-dom.json`, JSON.stringify(dump, null, 1))
writeFileSync(`${repo}/apps/desktop-egui/out/show-editor-texts-raw.json`, JSON.stringify(dump.texts, null, 1))
console.log('dom saved: els', dump.els.length, 'texts', dump.texts.length, 'svgs', dump.svgs.length, 'imgs', dump.imgs.length)

// ---- 参考截图（原生 125%，设备像素 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/show-editor-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/show-editor-dark.png')

// 近景：预览区 / 时间线 / 属性面板（标定用）
for (const [name, sel] of [['preview', '.sequence-preview'], ['timeline', '.sequence-timeline'], ['inspector', '.sequence-inspector'], ['library', '.sequence-library']]) {
  const el = page.locator(sel)
  if (await el.count()) {
    const box = await el.boundingBox()
    if (box) await page.screenshot({ path: `${repo}/apps/desktop-egui/out/show-editor-${name}.png`, scale: 'device', clip: box })
  }
}
console.log('crops saved')

await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await cdp.detach().catch(() => {})
process.exit(0)
