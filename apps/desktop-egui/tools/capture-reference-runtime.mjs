// 采集 Electron 原版「设置 → 运行方式」参考截图 + 几何/样式/文案。
//
// 前置：electron.exe --no-sandbox --remote-debugging-port=9334 "<repo>"
//       窗口客户区 2000×1250 物理（1600×1000 CSS @125% DPI）
// 然后：node apps/desktop-egui/tools/capture-reference-runtime.mjs
//
// 输出：
//   docs/pixel-ref/settings-runtime-dark.png          2000×1250 设备像素
//   apps/desktop-egui/out/reference-geometry-runtime.json  DOM 几何/样式/文案（实现侧对照用）
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9334'
const sleep = ms => new Promise(r => setTimeout(r, ms))

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('找不到 TooDesktop 主窗口'); process.exit(1) }
page.setDefaultTimeout(15000)
const cdp = await page.context().newCDPSession(page)

// ---- 视口必须是 1600×1000 CSS @ 125%（= 2000×1250 设备像素）----
// 优先使用「原生 125%」：electron 以 --force-device-scale-factor=1.25 启动、窗口
// 1600×1000 DIP（物理 2000×1250），此时 Chromium 的文本光栅与历史参考图（真 125%）
// 完全同路径。只有显示缩放不是 125% 且没有原生 DSF 时，才退回 CDP device metrics
// 模拟（布局/几何一致，但文字相位可能与历史参考图不同，验收前需确认）。
let nativeDsf = false
const vp0 = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
if (vp0.w === 1600 && vp0.h === 1000 && Math.abs(vp0.dpr - 1.25) < 0.01) nativeDsf = true
else await cdp.send('Emulation.setDeviceMetricsOverride', { width: 1600, height: 1000, deviceScaleFactor: 1.25, mobile: false })
await sleep(300)
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', vp, 'nativeDsf:', nativeDsf)
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25'); process.exit(1)
}

// ---- 首次启动向导：跳过，稍后设置 ----
const skip = page.getByRole('button', { name: '跳过，稍后设置' })
if (await skip.count()) {
  console.log('跳过首次启动向导')
  await skip.first().click()
  await page.locator('.app-shell').waitFor({ timeout: 15000 })
  await sleep(800)
}

// ---- 深色主题（参考图为深色）----
const resolved = await page.evaluate(() => document.documentElement.dataset.theme || '')
if (resolved !== 'dark') {
  await page.locator('.appearance-control select').selectOption('dark')
  await sleep(500)
  console.log('主题切换:', resolved, '->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
}

// ---- 关掉导览气泡 ----
async function dismissTour(where) {
  for (let i = 0; i < 4; i++) {
    const visible = await page.evaluate(() => {
      const root = document.querySelector('.guided-tour')
      if (!root || root.dataset.hidden === 'true') return false
      const bubble = root.querySelector('.guided-tour-bubble')
      const btn = [...root.querySelectorAll('.guided-tour-bubble button')].find(b => /跳过|关闭/.test(b.innerText))
      if (btn) { btn.click(); return 'clicked:' + btn.innerText }
      return bubble ? 'no-button' : true
    })
    if (!visible) break
    console.log(`关闭导览气泡(${where}):`, visible)
    await page.keyboard.press('Escape').catch(() => {})
    await sleep(400)
  }
}

// ---- 导航：设置 → 运行方式 ----
await dismissTour('导航前')
await page.locator('.studio-sidebar').getByRole('button', { name: /^设置/ }).first().click()
await page.locator('.settings-nav').waitFor()
await dismissTour('设置页')
await page.locator('.settings-nav').getByRole('button', { name: /^运行方式/ }).first().click()
await page.locator('.settings-content section[aria-label="运行方式"]').waitFor()
await page.locator('.tuling-settings').waitFor()
await sleep(1200) // 等 tuling 状态读取（models/local）稳定

// 滚动容器归零（参考图从顶部开始）
await page.evaluate(() => {
  for (const el of [document.querySelector('.settings-content'), document.querySelector('.settings-page'), document.scrollingElement]) if (el) el.scrollTop = 0
})
await dismissTour('导航后')
// 焦点归零：参考图里设置导航的 active 项**没有焦点环**（`.settings-nav button:focus`
// 才画 outline）。把焦点 blur 掉，采集结果与「非键盘焦点」状态一致且可复现。
await page.evaluate(() => document.activeElement?.blur?.())
await sleep(500)

// ---- 关键数据（静态复刻的数据来源）----
const data = await page.evaluate(async () => {
  const r = await window.too.tuling({ type: 'models' }).catch(e => ({ ok: false, error: String(e) }))
  return r.ok ? {
    settings: r.state.settings,
    voiceKeys: r.state.voiceKeys,
    models: (r.models || []).map(m => ({ id: m.id, name: m.name, model: m.model, baseUrl: m.baseUrl, hasKey: m.hasKey })),
    local: r.local,
  } : r
})
console.log('tuling:', JSON.stringify(data).slice(0, 3000))

// ---- DOM 几何 / 样式 / 文案 ----
const dump = await page.evaluate(() => {
  const STYLE_PROPS = ['fontSize', 'fontWeight', 'fontFamily', 'lineHeight', 'letterSpacing', 'color', 'backgroundColor',
    'borderTopWidth', 'borderRightWidth', 'borderBottomWidth', 'borderLeftWidth', 'borderTopColor', 'borderBottomColor',
    'borderTopLeftRadius', 'borderTopRightRadius', 'borderBottomLeftRadius', 'borderBottomRightRadius',
    'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'marginTop', 'marginRight', 'marginBottom', 'marginLeft',
    'display', 'flexDirection', 'alignItems', 'justifyContent', 'gap', 'rowGap', 'columnGap', 'gridTemplateColumns',
    'minHeight', 'minWidth', 'width', 'height', 'opacity', 'textAlign', 'whiteSpace', 'overflow']
  const rect = el => {
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }
  }
  const styles = el => {
    const cs = getComputedStyle(el)
    const out = {}
    for (const p of STYLE_PROPS) { const v = cs[p]; if (v && v !== 'normal' && v !== 'none' && v !== 'auto') out[p] = v }
    return out
  }
  const node = (el, path) => {
    const out = { path, tag: el.tagName.toLowerCase(), cls: el.className && typeof el.className === 'string' ? el.className : '', rect: rect(el), styles: styles(el) }
    const text = (el.childNodes.length && [...el.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent).join('').trim()) || ''
    if (text) out.ownText = text
    if (el.tagName === 'svg' || el.tagName === 'SVG') out.svg = { w: +el.getAttribute('width') || null, h: +el.getAttribute('height') || null, cls: el.getAttribute('class') || '' }
    if (el.tagName === 'INPUT') out.input = { type: el.type, placeholder: el.placeholder, value: el.value }
    return out
  }
  const content = document.querySelector('.settings-content')
  const nodes = []
  const walk = (el, path) => {
    nodes.push(node(el, path))
    let i = 0
    for (const child of el.children) {
      walk(child, path + '/' + (child.className && typeof child.className === 'string' ? child.className.split(' ')[0] : child.tagName.toLowerCase()) + '[' + i++ + ']')
    }
  }
  if (content) walk(content, '.settings-content')
  const rectOf = sel => { const el = document.querySelector(sel); return el ? rect(el) : null }
  const styleOf = (sel, props) => { const el = document.querySelector(sel); if (!el) return null; const cs = getComputedStyle(el); return Object.fromEntries(props.map(p => [p, cs[p]])) }
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio, scrollX, scrollY },
    scroll: {
      content: (() => { const el = document.querySelector('.settings-content'); return el ? { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight, clientHeight: el.clientHeight } : null })(),
      page: (() => { const el = document.querySelector('.settings-page'); return el ? { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight, clientHeight: el.clientHeight } : null })(),
      body: { scrollTop: document.scrollingElement?.scrollTop, scrollHeight: document.scrollingElement?.scrollHeight },
    },
    rects: {
      appbar: rectOf('.appbar'), breadcrumb: rectOf('.studio-breadcrumb'), sidebar: rectOf('.studio-sidebar'),
      settingsPage: rectOf('.settings-page'), settingsNav: rectOf('.settings-nav'), settingsContent: rectOf('.settings-content'),
      section: rectOf('.settings-content > section'), header: rectOf('.settings-content header'),
      card: rectOf('.settings-content .settings-card'), tuling: rectOf('.tuling-settings'),
      wayTitle: rectOf('.tuling-way-title'), way: rectOf('.settings-choices.two.tuling-way'), wayBody: rectOf('.tuling-way-body'),
      summary: rectOf('.model-summary'), quick: rectOf('.tuling-quick-online'), advanced: rectOf('.tuling-advanced'),
      personas: rectOf('.tuling-personas'), footer: rectOf('.app-footer'),
    },
    styles: {
      h1: styleOf('.settings-nav h1', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily']),
      h2: styleOf('.settings-content header h2', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily', 'letterSpacing']),
      headerP: styleOf('.settings-content header p', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily']),
      card: styleOf('.settings-content .settings-card', ['padding', 'border', 'borderRadius', 'backgroundColor']),
      tuling: styleOf('.tuling-settings', ['display', 'flexDirection', 'gap']),
      h3: styleOf('.tuling-settings h3', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily']),
      textButton: styleOf('.tuling-way-title .text-button', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'gap', 'padding', 'minHeight', 'borderRadius', 'background', 'border']),
      wayButton: styleOf('.settings-choices.two.tuling-way button', ['fontSize', 'fontWeight', 'minHeight', 'borderRadius', 'border', 'padding', 'gap', 'display', 'flexDirection', 'alignItems', 'backgroundColor', 'color', 'textAlign']),
      wayButtonStrong: styleOf('.settings-choices.two.tuling-way button strong', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'display', 'alignItems', 'gap', 'fontFamily']),
      wayButtonSmall: styleOf('.settings-choices.two.tuling-way button small', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily']),
      waySelected: styleOf('.settings-choices.two.tuling-way button.selected', ['border', 'backgroundColor', 'color', 'borderColor']),
      summaryBox: styleOf('.model-summary', ['display', 'gridTemplateColumns', 'gap', 'padding', 'border', 'borderRadius', 'backgroundColor', 'alignItems']),
      summaryStrong: styleOf('.model-summary strong', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily']),
      summarySmall: styleOf('.model-summary small', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily']),
      summaryButton: styleOf('.model-summary button', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'padding', 'minHeight', 'border', 'borderRadius', 'backgroundColor', 'display', 'alignItems', 'gap']),
      note: styleOf('.settings-note', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily']),
      personaButton: styleOf('.tuling-personas button', ['fontSize', 'fontWeight', 'minHeight', 'padding', 'border', 'borderRadius', 'gap', 'backgroundColor', 'textAlign', 'color']),
      personaStrong: styleOf('.tuling-personas button strong', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily']),
      personaSmall: styleOf('.tuling-personas button small', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily']),
      advancedSummary: styleOf('.tuling-advanced summary', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'padding', 'listStyleType', 'display']),
      sectionH3: styleOf('.tuling-settings > section:nth-of-type(2) h3', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin', 'fontFamily']),
    },
    navButtons: [...document.querySelectorAll('.settings-nav button')].map(el => ({ rect: rect(el), text: (el.innerText || '').trim(), cls: el.className, icon: el.querySelector('svg')?.getAttribute('class') || '' })),
    contentText: content?.innerText || '',
    contentHTML: content?.innerHTML || '',
    nodes,
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/reference-geometry-runtime.json`, JSON.stringify({ data, dump }, null, 2))
console.log('geometry saved; content scrollHeight =', dump.scroll.content?.scrollHeight, 'clientHeight =', dump.scroll.content?.clientHeight)
console.log('contentText:\n' + dump.contentText)

// ---- 落盘前守卫：仍在本屏 + 视口未漂（并发导航会导致截错屏）----
const guard = await page.evaluate(() => ({
  target: !!document.querySelector('.settings-content section[aria-label="运行方式"]'),
  active: document.querySelector('.settings-nav button.active')?.innerText || null,
  vp: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
}))
console.log('guard:', JSON.stringify(guard))
if (!guard.target || guard.vp.w !== 1600 || guard.vp.h !== 1000 || Math.abs(guard.vp.dpr - 1.25) > 0.01) {
  console.error('落盘守卫失败：不在「运行方式」屏或视口漂移，放弃本次截图')
  if (!nativeDsf) await cdp.send('Emulation.clearDeviceMetricsOverride').catch(() => {})
  await browser.close().catch(() => {})
  process.exit(1)
}

// ---- 参考截图（设备像素 = 2000×1250；Playwright 的 scale:'device' 在 CDP 连入时
//      仍按 dpr=1 算尺寸，故走 Page.captureScreenshot 原始通道）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.bringToFront().catch(() => {})
const shot = await cdp.send('Page.captureScreenshot', { format: 'png', fromSurface: true, captureBeyondViewport: false })
writeFileSync(`${repo}/docs/pixel-ref/settings-runtime-dark.png`, Buffer.from(shot.data, 'base64'))
console.log('screenshot saved: docs/pixel-ref/settings-runtime-dark.png')
if (!nativeDsf) await cdp.send('Emulation.clearDeviceMetricsOverride').catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
