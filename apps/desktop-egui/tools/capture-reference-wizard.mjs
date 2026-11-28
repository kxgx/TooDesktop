// 采集 Electron 原版「首次启动配置向导」参考截图 + 全量 DOM 几何（Skia 复刻对照用）。
//
// 触发条件：`settings.setupDone === false`（全新空 TOO_DATA_DIR → 无配置 → 首启向导）。
// 前置（原生 125%，避免 DevTools 视口仿真在 Electron 上截屏挂死）：
//   $env:TOO_DATA_DIR="<repo>\apps\desktop-egui\out\wizard-ref-data-1"   # 必须是空目录
//   $env:ELECTRON_RUN_AS_NODE=$null                                      # 必须清掉，否则 electron.exe 走 node 模式
//   electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9341 "<repo>"
//   pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>           # 客户区钉到 2000×1250 物理 = 1600×1000 CSS
// 然后：node tools/capture-reference-wizard.mjs
//
// 输出：
//   docs/pixel-ref/wizard-dark.png          2000×1250 设备像素（125%，深色，第一步「运行方式」）
//   apps/desktop-egui/out/wizard-dom.json   元素矩形/计算样式/文本行盒/SVG/图片/主题令牌
//
// 主题：首启数据目录没有 localStorage 偏好，默认跟随系统（本机为浅色）。
// 参考图要深色：直接改 `documentElement.dataset.theme`（与 appearance.ts 写的是同一个属性）。
// 不用「写 localStorage 再 reload」：reload 会让向导多跑一轮首启状态查询，
// 实测出现过 `useSetupNeeded` 取 state 失败 → 直接落到主界面（向导消失）。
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

// ---- 深色主题（参考图为深色）：直接切 dataset.theme，不 reload ----
const theme0 = await page.evaluate(() => document.documentElement.dataset.theme || '')
if (theme0 !== 'dark') {
  await page.evaluate(() => { document.documentElement.dataset.theme = 'dark' })
  await sleep(400)
  console.log('theme ->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
}
await page.locator('.setup-wizard').waitFor({ timeout: 25000 })
// 截屏前把窗口带到前台：窗口被其它实例遮挡时 Chromium 合成器不出帧，
// `page.screenshot()` 会一直等到 30s 超时（实测）。
await page.bringToFront().catch(() => {})
// 硬件行是异步 `model-status` 回来后才出现（本机真实数据，参考图固定为这一份）
await page.locator('.setup-hw').waitFor({ timeout: 25000 }).catch(() => {})
await page.evaluate(() => document.fonts.ready)
await page.waitForFunction(() => [...document.images].every(i => i.complete), null, { timeout: 15000 }).catch(() => {})
await sleep(1200)

const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', JSON.stringify(vp))
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25：请用 --force-device-scale-factor=1.25 启动并把客户区钉到 2000×1250')
  process.exit(1)
}

// ---- 全量几何/文本/SVG/图片 ----
const dump = await page.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3), right: +r.right.toFixed(3), bottom: +r.bottom.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 80)
  const pa = el => { const out = []; for (let e = el; e && out.length < 6; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 40)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderTopStyle', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'rowGap', 'columnGap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'outlineOffset', 'zIndex', 'objectFit', 'objectPosition', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'minWidth', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns', 'gridTemplateRows', 'flexWrap', 'cursor', 'appRegion']
  const style = el => { const cs = getComputedStyle(el); const o = Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])); return o }

  const els = []
  for (const el of document.querySelectorAll('.setup-wizard *')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'svg', 'title', 'br', 'polyline', 'polygon', 'ellipse'].includes(tag)) continue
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
    els.push({ tag, cls: cls(el), chain: pa(el), rect: R(el), style: style(el), bg, hasBgImage, text: (el.innerText || '').trim().slice(0, 200) })
  }

  const texts = []
  const walker = document.createTreeWalker(document.querySelector('.setup-wizard'), NodeFilter.SHOW_TEXT)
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
  for (const s of document.querySelectorAll('.setup-wizard svg')) {
    const r = s.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(s)
    svgs.push({ cls: s.getAttribute('class'), chain: pa(s), rect: R(s), color: cs.color, width: cs.width, height: cs.height, strokeWidth: cs.strokeWidth, outer: s.outerHTML.slice(0, 900) })
  }

  const imgs = []
  for (const i of document.querySelectorAll('.setup-wizard img')) {
    const r = i.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(i)
    imgs.push({ chain: pa(i), rect: R(i), src: i.currentSrc.startsWith('data:') ? i.currentSrc.slice(0, 120) : i.currentSrc.slice(-120), naturalW: i.naturalWidth, naturalH: i.naturalHeight, objectFit: cs.objectFit, opacity: cs.opacity })
  }

  // 步骤条：li / 步标 / 步名 / 分隔符（li+li::before）
  const steps = [...document.querySelectorAll('.setup-steps li')].map(li => {
    const mark = li.querySelector('.setup-step-mark'), name = li.querySelector('.setup-step-name')
    const ps = getComputedStyle(li, '::before')
    const mcs = mark ? getComputedStyle(mark) : null
    return {
      state: li.dataset.state, ariaCurrent: li.getAttribute('aria-current'),
      li: R(li), mark: mark ? R(mark) : null, name: name ? R(name) : null,
      liStyle: style(li), before: { content: ps.content, width: ps.width, height: ps.height, background: ps.backgroundColor, display: ps.display, margin: ps.margin },
      markStyle: mcs ? { width: mcs.width, height: mcs.height, border: mcs.border, borderRadius: mcs.borderRadius, background: mcs.backgroundColor, color: mcs.color, fontSize: mcs.fontSize, fontWeight: mcs.fontWeight, lineHeight: mcs.lineHeight } : null,
      text: li.innerText.trim(),
    }
  })

  const wayButtons = [...document.querySelectorAll('.tuling-way button')].map(b => {
    const icon = b.querySelector('svg'), strong = b.querySelector('strong'), small = b.querySelector('small')
    return { rect: R(b), pressed: b.getAttribute('aria-pressed'), cls: b.className, style: style(b), icon: icon ? R(icon) : null, strong: strong ? R(strong) : null, small: small ? R(small) : null, text: b.innerText.trim(), strongHtml: strong?.innerHTML || '', smallHtml: small?.innerHTML || '' }
  })

  const footButtons = [...document.querySelectorAll('.setup-foot button')].map(b => {
    const icon = b.querySelector('svg')
    return { rect: R(b), cls: b.className, style: style(b), icon: icon ? R(icon) : null, text: b.innerText.trim(), disabled: b.disabled, outer: b.outerHTML.slice(0, 600) }
  })

  const root = document.querySelector('.setup-wizard')
  const rs = getComputedStyle(root)
  const custom = {}
  for (const p of ['--canvas', '--panel', '--field', '--hover', '--text', '--text-secondary', '--text-muted', '--text-faint', '--line', '--line-strong', '--accent-line', '--accent-wash', '--accent-text', '--accent-ink', '--accent-hover', '--pink', '--primary-bg', '--primary-text', '--shell', '--focus', '--radius-card', '--radius-control', '--titlebar-height', '--hover']) custom[p] = rs.getPropertyValue(p).trim()

  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    theme: document.documentElement.dataset.theme,
    scroll: { docH: document.documentElement.scrollHeight, winH: innerHeight, bodyScroll: document.body.scrollHeight },
    shellRects: Object.fromEntries(['.setup-wizard', '.setup-head', '.wordmark', '.setup-steps', '.setup-body', '.setup-card', '.setup-card > header', '.setup-hw', '.setup-foot', '.setup-foot > div', '.setup-summary'].map(sel => { const el = document.querySelector(sel); return [sel, el ? R(el) : null] })),
    custom, steps, wayButtons, footButtons,
    els, texts, svgs, imgs,
  }
})
mkdirSync(`${repo}/apps/desktop-egui/out`, { recursive: true })
writeFileSync(`${repo}/apps/desktop-egui/out/wizard-dom.json`, JSON.stringify(dump, null, 1))
console.log('dom saved: els', dump.els.length, 'texts', dump.texts.length, 'svgs', dump.svgs.length, 'imgs', dump.imgs.length)
console.log('steps:', dump.steps.map(s => `${s.state}:${s.text.replace(/\n/g, '|')}`).join(' / '))
console.log('wayButtons:', JSON.stringify(dump.wayButtons.map(b => ({ pressed: b.pressed, rect: b.rect, text: b.text }))))
console.log('custom:', JSON.stringify(dump.custom))

// ---- 参考截图（原生 125%，设备像素 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/wizard-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/wizard-dark.png')

await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
