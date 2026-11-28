// 采集 Electron 原版「AI 创作画布」参考截图 + 全量 DOM 几何（Skia 复刻对照用）。
//
// 前置（独立实例，避免与其它代理抢库/抢端口）：
//   $env:TOO_DATA_DIR="<repo>\apps\desktop-egui\out\creation-canvas-ref-data"
//   $env:ELECTRON_RUN_AS_NODE=$null
//   electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9338 "<repo>"
//   pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>   # 客户区 2000×1250 物理 = 1600×1000 CSS
// 然后：node tools/capture-reference-creation-canvas.mjs
//
// 输出：
//   docs/pixel-ref/creation-canvas-dark.png           2000×1250 设备像素（125%，深色）
//   apps/desktop-egui/out/creation-canvas-dom.json    元素矩形/计算样式/文本行盒/SVG/React Flow 变换与边
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9338'
const sleep = ms => new Promise(r => setTimeout(r, ms))

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
}
if (!page) { console.error('找不到 TooDesktop 主窗口'); process.exit(1) }
page.setDefaultTimeout(25000)
const cdp = await page.context().newCDPSession(page)

// 冻结动画（参考图为确定性单帧；React Flow 本身无动画，但导览/过渡需要）
await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] }).catch(() => {})
await sleep(300)

// 视口必须是 1600×1000 CSS @1.25（原生 force-device-scale-factor，不是 CDP 仿真）
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', JSON.stringify(vp))
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25：请用 --force-device-scale-factor=1.25 启动并把客户区钉到 2000×1250')
  process.exit(1)
}

// ---- 首次启动向导：跳过 ----
const skip = page.getByRole('button', { name: '跳过，稍后设置' })
if (await skip.count()) {
  console.log('跳过首次启动向导')
  await skip.first().click()
  await page.locator('.app-shell').waitFor({ timeout: 15000 })
  await sleep(800)
}

// ---- 深色主题（参考图为深色）----
async function ensureDark() {
  const theme = await page.evaluate(() => document.documentElement.dataset.theme || '')
  if (theme === 'dark') return
  const select = page.locator('.appearance-control select')
  if (await select.count()) { await select.selectOption('dark'); await sleep(500) }
  console.log('theme ->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
}
await ensureDark()

async function dismissTour(where) {
  for (let i = 0; i < 6; i++) {
    const state = await page.evaluate(() => {
      const root = document.querySelector('.guided-tour')
      if (!root || root.dataset.hidden === 'true') return 'none'
      const btn = [...root.querySelectorAll('.guided-tour-bubble button')].find(b => /跳过|关闭|知道了/.test(b.innerText))
      if (btn) { btn.click(); return 'clicked:' + btn.innerText }
      return root.querySelector('.guided-tour-bubble') ? 'no-button' : 'none'
    })
    if (state === 'none') return
    console.log(`导览(${where}):`, state)
    await page.keyboard.press('Escape').catch(() => {})
    await sleep(350)
  }
}
await dismissTour('导航前')

// ---- 导航：AI 创作 ----
await page.locator('.studio-sidebar').getByRole('button', { name: /^AI 创作/ }).first().click()
await page.locator('.generation-page:not([hidden]) .react-flow').waitFor({ timeout: 20000 })
await dismissTour('画布页')
// 等初始项目落盘（保存状态 等待保存 → 保存中 → 已保存）与 React Flow 测量稳定
await page.waitForFunction(() => document.querySelector('.canvas-save span')?.textContent === '已保存', null, { timeout: 15000 }).catch(() => {})
await sleep(2500)
await dismissTour('画布页2')
await sleep(500)

const state = await page.evaluate(() => ({
  theme: document.documentElement.dataset.theme,
  page: document.querySelector('.generation-page') ? 'generation' : 'other',
  nodes: document.querySelectorAll('.generation-node').length,
  edges: document.querySelectorAll('.react-flow__edge').length,
  selected: document.querySelectorAll('.generation-node.selected').length,
  save: document.querySelector('.canvas-save')?.innerText,
  project: document.querySelector('.studio-project-name')?.value,
  zoom: document.querySelector('.canvas-view-tools output')?.textContent,
  w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
}))
console.log('state:', JSON.stringify(state))
if (state.page !== 'generation' || state.theme !== 'dark' || state.nodes === 0) { console.error('状态不符，中止'); process.exit(2) }

// ---- 全量几何/文本/SVG/React Flow ----
const dump = await page.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 120)
  const pa = el => { const out = []; for (let e = el; e && out.length < 6; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 50)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'zIndex', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns', 'aspectRatio', 'objectFit', 'textOverflow', 'flex', 'strokeWidth', 'stroke']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }

  const els = []
  const root = document.querySelector('.app-shell')
  for (const el of root.querySelectorAll('*')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'svg', 'title', 'br', 'pattern', 'stop', 'lineargradient'].includes(tag)) continue
    const r = el.getBoundingClientRect()
    if (r.width < 0.5 || r.height < 0.5) continue
    const cs = getComputedStyle(el)
    const bg = cs.backgroundColor
    const hasBg = bg && bg !== 'rgba(0, 0, 0, 0)' && bg !== 'transparent'
    const hasBorder = ['Top', 'Right', 'Bottom', 'Left'].some(s => parseFloat(cs['border' + s + 'Width']) > 0 && cs['border' + s + 'Style'] !== 'none')
    const hasBgImage = cs.backgroundImage && cs.backgroundImage !== 'none'
    const direct = [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())
    const isInput = ['input', 'select', 'textarea', 'button', 'output', 'progress'].includes(tag)
    if (!hasBg && !hasBorder && !hasBgImage && !direct && !isInput) continue
    els.push({ tag, cls: cls(el), chain: pa(el), rect: R(el), style: style(el), bg, hasBgImage, text: (el.innerText || '').trim().slice(0, 200) })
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
    texts.push({ text: t.slice(0, 200), parent: cls(p), chain: pa(p), rect: R(p), lines, fontSize: cs.fontSize, fontWeight: cs.fontWeight, color: cs.color, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, textAlign: cs.textAlign, fontFamily: cs.fontFamily, whiteSpace: cs.whiteSpace })
  }

  const svgs = []
  for (const s of root.querySelectorAll('svg')) {
    const r = s.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(s)
    svgs.push({ cls: s.getAttribute('class'), chain: pa(s), rect: R(s), color: cs.color, width: cs.width, height: cs.height, strokeWidth: cs.strokeWidth, background: cs.backgroundColor, border: cs.border, outer: s.outerHTML.slice(0, 1200) })
  }

  const rf = {}
  for (const sel of ['.generation-stage', '.react-flow', '.react-flow__viewport', '.react-flow__background', '.react-flow__background pattern', '.react-flow__pane', '.react-flow__edges', '.react-flow__nodes']) {
    const el = document.querySelector(sel)
    if (!el) { rf[sel] = null; continue }
    rf[sel] = { rect: R(el), style: style(el), transform: getComputedStyle(el).transform, gap: getComputedStyle(el).getPropertyValue('--gap'), pattern: el.outerHTML.slice(0, 600) }
  }

  const nodes = [...document.querySelectorAll('.generation-node')].map(n => {
    const q = s => n.querySelector(s)
    const rr = s => { const e = q(s); return e ? R(e) : null }
    return {
      cls: n.className, aria: n.getAttribute('aria-label'), rect: R(n), style: style(n),
      header: rr('header'), body: rr('.canvas-node-body'), text: rr('.canvas-text-content'), media: rr('.canvas-media'),
      empty: rr('.canvas-media-empty'), footer: rr('footer'), progress: rr('progress'),
      handleL: rr('.react-flow__handle-left'), handleR: rr('.react-flow__handle-right'),
      handles: [...n.querySelectorAll('.react-flow__handle')].map(h => ({ cls: h.className, rect: R(h), style: style(h) })),
      toolbar: rr('.canvas-node-tools'), composer: rr('.canvas-composer'), composerPosition: rr('.canvas-composer-position'),
      composerHeader: rr('.canvas-composer > header'), composerInputs: rr('.composer-inputs'), refs: rr('.canvas-references'),
      addTools: rr('.reference-add-tools'), textarea: rr('textarea'), hint: rr('.composer-hint'), bottom: rr('.canvas-composer-bottom'),
      submit: rr('.canvas-submit'), options: rr('.generation-options'), duration: rr('.generation-duration'),
      texts: [...n.querySelectorAll('header span, footer span, .canvas-text-content, .canvas-media-empty span, .composer-hint, .canvas-composer > header, .composer-mode strong, .composer-mode > span, .reference-add-tools button, .canvas-submit')].map(e => ({ cls: e.className, text: e.innerText, rect: R(e), style: style(e) })),
    }
  })

  const edges = [...document.querySelectorAll('.react-flow__edge')].map(e => ({
    cls: e.className, rect: R(e), path: e.querySelector('path')?.getAttribute('d') || '', pathStyle: e.querySelector('path') ? style(e.querySelector('path')) : null,
    marker: e.querySelector('path')?.getAttribute('marker-end') || '', html: e.outerHTML.slice(0, 700),
  }))

  const shellRects = Object.fromEntries([
    '.app-shell', '.appbar', '.appbar .wordmark', '.appbar .wordmark img', '.studio-breadcrumb', '#workspace-title', '#workspace-actions',
    '.appbar-tools', '.studio-sidebar', '.studio-sidebar nav', '.studio-secondary', '.studio-nav-heading', '.generation-project-list',
    '.studio-sidebar-bottom', '.workspace', '.generation-workspace', '.generation-page', '.generation-stage', '.app-footer', '#workspace-status',
    '.canvas-toolbar', '.canvas-view-tools', '.canvas-add', '.canvas-toolbar button', '.studio-project-name', '.canvas-save',
    '.canvas-connection-tools', '.canvas-add-menu', '.generation-node.selected', '.canvas-node-tools', '.canvas-composer',
  ].map(sel => { const el = document.querySelector(sel); return [sel, el ? R(el) : null] }))

  const tools = [...document.querySelectorAll('.canvas-toolbar button')].map(b => ({ aria: b.getAttribute('aria-label'), pressed: b.getAttribute('aria-pressed'), rect: R(b), style: style(b) }))
  const viewTools = [...document.querySelectorAll('.canvas-view-tools > *')].map(b => ({ tag: b.tagName, aria: b.getAttribute('aria-label'), text: b.textContent, rect: R(b), style: style(b) }))

  const custom = {}
  const cs = getComputedStyle(document.querySelector('.generation-page'))
  for (const p of ['--generation-canvas', '--generation-grid', '--generation-node', '--generation-node-header', '--generation-node-line', '--generation-handle', '--generation-edge', '--panel', '--field', '--line', '--line-strong', '--accent-wash', '--accent-text', '--accent-line', '--primary-bg', '--primary-text', '--pink', '--text', '--text-secondary', '--text-muted', '--text-faint', '--sidebar-width', '--titlebar-height', '--statusbar-height']) custom[p] = cs.getPropertyValue(p).trim()

  return { viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio }, shellRects, custom, els, texts, svgs, rf, nodes, edges, tools, viewTools, html: document.querySelector('.generation-workspace')?.innerHTML.slice(0, 60000) }
})
writeFileSync(`${repo}/apps/desktop-egui/out/creation-canvas-dom.json`, JSON.stringify(dump, null, 1))
console.log('dom saved: els', dump.els.length, 'texts', dump.texts.length, 'svgs', dump.svgs.length, 'nodes', dump.nodes.length, 'edges', dump.edges.length)

// ---- 参考截图（原生 125%，设备像素 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/creation-canvas-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/creation-canvas-dark.png')

await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
