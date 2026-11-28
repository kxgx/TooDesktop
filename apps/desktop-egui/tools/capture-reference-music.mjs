// 采集 Electron 原版「音乐模式」弹窗（默认态，无外部音频）参考截图 + 全量 DOM 几何。
//
// 前置（原生 125% 独立实例，避免 DevTools 视口仿真在 Electron 上截屏挂死）：
//   $env:TOO_DATA_DIR="<repo>\apps\desktop-egui\out\music-ref-data"
//   Remove-Item Env:ELECTRON_RUN_AS_NODE
//   electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9355 "<repo>"
//   pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>       # 客户区 2000×1250 物理 = 1600×1000 CSS
//   node tools/capture-reference-music.mjs
//
// 输出：
//   docs/pixel-ref/music-mode-dark.png         2000×1250 设备像素（125%，深色，弹窗打开）
//   apps/desktop-egui/out/music-background.png 同一实例、弹窗打开前的同帧底图（校验底图未被遮挡/状态一致）
//   apps/desktop-egui/out/music-dom.json       弹窗及全部元素的矩形/计算样式/文本行盒/伪元素
//
// 入口：角色主页（page='tuling'）底部播放条 `.desktop-music-button` → `MusicPanel`（`<dialog>`）。
// 默认态：没有系统音频（music.monitor 由核心上报），因此不会出现「这首歌，交给图零零打碟？」
// 邀请卡；弹窗显示 ui-spec §3.10 的「音乐模式」默认文案。这里如实记录该状态。
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9355'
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
// 冻结三维动效（应用自带 prefers-reduced-motion：静止姿态、无呼吸），使底图是确定性单帧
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

// ---- 导航：角色主页（音乐模式入口在底部播放条）----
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
await page.bringToFront().catch(() => {})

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
    musicButton: document.querySelector('.desktop-music-button')?.innerText?.trim(),
    musicButtonDisabled: document.querySelector('.desktop-music-button')?.disabled,
    reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
    w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
  }
})
console.log('state:', JSON.stringify(state))
if (state.page !== 'wardrobe' || state.theme !== 'dark') { console.error('状态不符，中止'); process.exit(2) }

// ---- 弹窗打开前的同帧底图（用于校验背景未被其它状态改变）----
await page.screenshot({ path: `${repo}/apps/desktop-egui/out/music-background.png`, scale: 'device' })
console.log('background shot saved')

// ---- 打开音乐模式弹窗（默认态）----
const button = page.locator('.desktop-music-button')
if (!await button.count()) { console.error('找不到音乐模式入口'); process.exit(3) }
await button.click()
await page.locator('dialog.music-panel[open]').waitFor({ timeout: 20000 })
await sleep(1200)
await dismissTour('弹窗后')

const modal = await page.evaluate(() => {
  const dlg = document.querySelector('dialog.music-panel')
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3) } }
  const cs = getComputedStyle(dlg)
  return {
    rect: R(dlg), active: document.activeElement?.outerHTML?.slice(0, 120),
    backdrop: getComputedStyle(dlg, '::backdrop').backgroundColor,
    style: { border: cs.border, padding: cs.padding, background: cs.backgroundColor, color: cs.color, width: cs.width, height: cs.height, margin: cs.margin, inset: cs.inset, fontFamily: cs.fontFamily, fontSize: cs.fontSize, colorScheme: cs.colorScheme },
    text: dlg.innerText,
  }
})
console.log('modal:', JSON.stringify(modal))

// ---- 全量几何/文本/SVG/伪元素（弹窗在 top layer，仍可用 querySelectorAll）----
const dump = await page.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 90)
  const pa = el => { const out = []; for (let e = el; e && out.length < 7; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 50)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'outlineOffset', 'zIndex', 'objectFit', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns', 'appearance', 'accentColor', 'colorScheme']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }

  const els = []
  for (const el of document.querySelectorAll('dialog.music-panel, dialog.music-panel *')) {
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'svg', 'title', 'br'].includes(el.tagName.toLowerCase())) continue
    const r = el.getBoundingClientRect()
    if (r.width < 0.2 || r.height < 0.2) continue
    const cs = getComputedStyle(el)
    if (cs.display === 'none' || cs.visibility === 'hidden') continue
    const before = getComputedStyle(el, '::before'), after = getComputedStyle(el, '::after')
    const pseudo = p => ({ content: p.content, width: p.width, height: p.height, background: p.backgroundColor, color: p.color, fontSize: p.fontSize, fontWeight: p.fontWeight, lineHeight: p.lineHeight, borderRadius: p.borderRadius, display: p.display })
    els.push({ tag: el.tagName.toLowerCase(), cls: cls(el), chain: pa(el), rect: R(el), style: style(el), text: (el.innerText || '').trim().slice(0, 200), before: pseudo(before), after: pseudo(after) })
  }

  const texts = []
  const walker = document.createTreeWalker(document.querySelector('dialog.music-panel'), NodeFilter.SHOW_TEXT)
  for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
    const t = tn.textContent.replace(/\s+/g, ' ').trim()
    if (!t) continue
    const p = tn.parentElement
    if (!p || p.closest('svg')) continue
    const r = p.getBoundingClientRect()
    const cs = getComputedStyle(p)
    const range = document.createRange(); range.selectNodeContents(tn)
    const lines = [...range.getClientRects()].map(b => ({ x: +b.x.toFixed(3), y: +b.y.toFixed(3), w: +b.width.toFixed(3), h: +b.height.toFixed(3) }))
    texts.push({ text: t, parent: cls(p), chain: pa(p), rect: R(p), lines, fontSize: cs.fontSize, fontWeight: cs.fontWeight, color: cs.color, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, fontFamily: cs.fontFamily })
  }

  const svgs = []
  for (const s of document.querySelectorAll('dialog.music-panel svg')) {
    const r = s.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(s)
    svgs.push({ cls: s.getAttribute('class'), chain: pa(s), rect: R(s), color: cs.color, width: cs.width, height: cs.height, strokeWidth: cs.strokeWidth, outer: s.outerHTML.slice(0, 1200) })
  }

  const dlg = document.querySelector('dialog.music-panel')
  const custom = {}
  const csd = getComputedStyle(dlg)
  for (const p of ['--panel', '--field', '--line', '--line-strong', '--text', '--text-secondary', '--text-muted', '--pink', '--primary-bg', '--primary-text', '--accent-ink', '--accent-text', '--modal-backdrop', '--focus', '--radius-control', '--font-label']) custom[p] = csd.getPropertyValue(p).trim()
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    dialog: (() => { const c = getComputedStyle(dlg); return { rect: R(dlg), backdrop: getComputedStyle(dlg, '::backdrop').backgroundColor, borderWidth: c.borderWidth, borderColor: c.borderColor, background: c.backgroundColor, color: c.color, colorScheme: c.colorScheme, fontFamily: c.fontFamily, fontSize: c.fontSize } })(),
    activeElement: document.activeElement?.outerHTML?.slice(0, 160),
    custom,
    els,
    texts,
    svgs,
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/music-dom.json`, JSON.stringify(dump, null, 1))
console.log('dom saved: els', dump.els.length, 'texts', dump.texts.length, 'svgs', dump.svgs.length)

// ---- 参考截图（原生 125%，设备像素 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/music-mode-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/music-mode-dark.png')

// ---- 确定性：1 秒后再拍一张（Python 侧比较 SHA）----
await sleep(1000)
await page.screenshot({ path: `${repo}/apps/desktop-egui/out/music-mode-second.png`, scale: 'device' })
console.log('second shot saved')

await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
