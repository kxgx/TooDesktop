// 采集 Electron 原版「衣橱 / 角色主页」参考截图 + 全量 DOM 几何（Skia 复刻对照用）。
//
// 前置（原生 125% 实例，避免 DevTools 视口仿真在 Electron 上截屏挂死）：
//   $env:TOO_DATA_DIR="<repo>\apps\desktop-egui\out\wardrobe-ref"      # 独立数据目录，避免与其它实例抢库
//   $env:ELECTRON_RUN_AS_NODE=$null                                     # 必须清掉，否则 electron.exe 走 node 模式
//   electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9337 "<repo>"
//   pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>          # 客户区钉到 2000×1250 物理 = 1600×1000 CSS
// 然后：node tools/capture-reference-wardrobe.mjs
//
// 输出：
//   docs/pixel-ref/wardrobe-dark.png          2000×1250 设备像素（125%，深色）
//   apps/desktop-egui/out/wardrobe-dom.json   元素矩形/计算样式/文本行盒/SVG/图片
//
// 说明：舞台是 Three.js 实时三维动画。参考图在 `prefers-reduced-motion: reduce` 下采集
// （应用自带的静止姿态：呼吸/摆动幅度为 0），使参考图是确定性的单帧；Rust 侧是静态屏，
// 因此静态复刻对应「静止姿态」这一确定状态（见 docs/pixel-ref/wardrobe-report.md）。
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9337'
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

// 视口必须是 1600×1000 CSS @1.25（原生 force-device-scale-factor，不是 CDP 仿真）
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', JSON.stringify(vp))
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25：请用 --force-device-scale-factor=1.25 启动并把客户区钉到 2000×1250')
  process.exit(1)
}
// 冻结三维动效（应用自带 prefers-reduced-motion：静止姿态、无呼吸）
await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
await sleep(500)
await dismissTour('初始')

// ---- 深色主题（参考图为深色）----
async function ensureDark() {
  const theme = await page.evaluate(() => document.documentElement.dataset.theme || '')
  if (theme === 'dark') return
  await dismissTour('切主题前')
  await page.locator('.studio-sidebar').getByRole('button', { name: /^设置/ }).first().click()
  await page.locator('.settings-nav').waitFor({ timeout: 20000 })
  await dismissTour('设置页')
  const control = page.locator('.appearance-control select')
  if (await control.count()) {
    await control.selectOption('dark')
    await sleep(600)
  } else {
    // 外观项可能在「设置 → 外观」页
    const nav = page.locator('.settings-nav').getByRole('button', { name: /^外观/ }).first()
    if (await nav.count()) {
      await nav.click()
      await sleep(400)
      const select = page.locator('.settings-content select').first()
      if (await select.count()) { await select.selectOption('dark'); await sleep(600) }
    }
  }
  console.log('theme ->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
}
await ensureDark()

// ---- 导航：角色主页 ----
await page.locator('.studio-sidebar').getByRole('button', { name: /^角色/ }).first().click()
await page.locator('.character-showroom').waitFor({ timeout: 20000 })
await dismissTour('角色页')
await page.waitForFunction(() => {
  const s = document.querySelector('.character-stage')
  const sr = document.querySelector('.character-showroom')
  return s && sr && ['ready', 'error'].includes(s.dataset.state) && sr.dataset.drawerOpen === 'true'
}, null, { timeout: 25000 }).catch(() => {})
await sleep(2200)
await dismissTour('角色页2')

// ---- 选中「衬衣」（与原版默认装扮一致；若已是别套则点选）----
const selectedName = await page.evaluate(() => document.querySelector('.wardrobe-pick[aria-pressed="true"] strong')?.innerText?.trim() || '')
if (selectedName !== '衬衣') {
  const tile = page.locator('.wardrobe-pick', { hasText: '衬衣' }).first()
  if (await tile.count()) { await tile.click(); await sleep(1800) }
}
await dismissTour('选装扮后')
await sleep(800)

const state = await page.evaluate(() => {
  const sr = document.querySelector('.character-showroom')
  const st = document.querySelector('.character-stage')
  return {
    page: document.querySelector('.character-library') ? 'wardrobe' : 'other',
    theme: document.documentElement.dataset.theme,
    drawer: sr?.dataset.drawerOpen, panel: sr?.dataset.panel,
    stageState: st?.dataset.state, stageFrames: st?.dataset.frames, stageBreath: st?.dataset.breath,
    outfit: st?.dataset.outfit, palette: st?.dataset.palette, pattern: st?.dataset.pattern,
    selected: document.querySelector('.wardrobe-pick[aria-pressed="true"] strong')?.innerText?.trim(),
    reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
    w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
  }
})
console.log('state:', JSON.stringify(state))
if (state.page !== 'wardrobe' || state.theme !== 'dark') { console.error('状态不符，中止'); process.exit(2) }

// ---- 全量几何/文本/SVG/图片 ----
const dump = await page.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 80)
  const pa = el => { const out = []; for (let e = el; e && out.length < 6; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 40)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'zIndex', 'objectFit', 'objectPosition', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }

  const els = []
  for (const el of document.querySelectorAll('.app-shell *')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'svg', 'title', 'br'].includes(tag)) continue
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
    texts.push({ text: t.slice(0, 160), parent: cls(p), chain: pa(p), rect: R(p), lines, fontSize: cs.fontSize, fontWeight: cs.fontWeight, color: cs.color, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, textAlign: cs.textAlign, fontFamily: cs.fontFamily })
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
    imgs.push({ chain: pa(i), rect: R(i), src: i.currentSrc.startsWith('data:') ? i.currentSrc.slice(0, 120) : i.currentSrc.slice(-120), naturalW: i.naturalWidth, naturalH: i.naturalHeight, objectFit: cs.objectFit, objectPosition: cs.objectPosition, opacity: cs.opacity })
  }

  const tiles = [...document.querySelectorAll('.wardrobe-tile')].map(t => {
    const art = t.querySelector('.wardrobe-art'), pick = t.querySelector('.wardrobe-pick'), img = t.querySelector('img')
    return { name: t.innerText.trim(), palette: t.dataset.wardrobePalette, room: getComputedStyle(art).backgroundColor, art: R(art), pick: R(pick), figure: img ? R(img) : null, img: img ? { nw: img.naturalWidth, nh: img.naturalHeight } : null, figureStyle: img ? style(img.parentElement) : null }
  })

  const custom = {}
  const sr = document.querySelector('.character-showroom')
  const csr = getComputedStyle(sr)
  for (const p of ['--wardrobe-drawer-width', '--wardrobe-reserved', '--wardrobe-room', '--wardrobe-paper', '--wardrobe-ink', '--wardrobe-portal-veil', '--wardrobe-portal-ink', '--wardrobe-control-line', '--wardrobe-apply-bg', '--wardrobe-apply-hover', '--wardrobe-apply-ink', '--wardrobe-front', '--wardrobe-back', '--wardrobe-edge', '--panel', '--field', '--canvas', '--line', '--pink', '--accent-wash', '--accent-text', '--text', '--text-muted', '--text-secondary', '--blue', '--hover']) custom[p] = csr.getPropertyValue(p).trim()

  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    shellRects: Object.fromEntries(['.app-shell', '.appbar', '.studio-sidebar', '.workspace', '.character-library', '.character-bar', '.character-showroom', '.character-stage-room', '.character-stage', '.character-stage-description', '.character-stage-viewport', '.wardrobe-desktop-action', '.character-content-peek', '.playback-bar', '.app-footer', '.wardrobe-rail', '.wardrobe-rail-header', '.wardrobe-filter-slot', '.wardrobe-grid', '.wardrobe-pagination', '.wardrobe-shortcuts'].map(sel => { const el = document.querySelector(sel); return [sel, el ? R(el) : null] })),
    custom,
    tiles,
    els,
    texts,
    svgs,
    imgs,
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/wardrobe-dom.json`, JSON.stringify(dump, null, 1))
console.log('dom saved: els', dump.els.length, 'texts', dump.texts.length, 'svgs', dump.svgs.length, 'imgs', dump.imgs.length)

// ---- 参考截图（原生 125%，设备像素 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/wardrobe-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/wardrobe-dark.png')

// ---- 125% 管线校验：设置→模型（与既有参考图逐像素对照）----
await page.locator('.studio-sidebar').getByRole('button', { name: /^设置/ }).first().click()
await page.locator('.settings-nav').waitFor({ timeout: 20000 })
await dismissTour('设置页')
await page.locator('.settings-nav').getByRole('button', { name: /^模型/ }).first().click()
await page.locator('.model-guide').waitFor({ timeout: 20000 })
await sleep(2500)
await dismissTour('模型页')
await sleep(400)
await page.screenshot({ path: `${repo}/apps/desktop-egui/out/validate-settings-125.png`, scale: 'device' })
console.log('validation shot saved')

await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
