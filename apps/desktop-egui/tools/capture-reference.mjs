// 采集 Electron 原版「设置 → 模型」参考截图（Playwright over CDP，驱动方式参考 scripts/click-test.mjs）。
//
// 前置：
//   1. electron.exe --no-sandbox --remote-debugging-port=9334 "<repo>"（清除 ELECTRON_RUN_AS_NODE）
//   2. Win32 把主窗口客户区调到 2000×1250 物理（1600×1000 CSS @ 125% DPI）
// 然后：node apps/desktop-egui/tools/capture-reference.mjs
//
// 输出：
//   docs/pixel-ref/settings-models-dark.png       2000×1250 设备像素
//   apps/desktop-egui/out/reference-geometry.json 关键元素几何/文案/运行时数据（实现侧对照用）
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

// ---- 视口必须是 1600×1000 CSS @ 125%（物理 2000×1250）----
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', vp)
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25，请先用 Win32 调整窗口客户区'); process.exit(1)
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

// ---- 关掉导览气泡（每页首次打开会自动弹）----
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

// ---- 导航：设置 → 模型 ----
await dismissTour('导航前')
await page.locator('.studio-sidebar').getByRole('button', { name: /^设置/ }).first().click()
await page.locator('.settings-nav').waitFor()
await dismissTour('设置页')
await page.locator('.settings-nav').getByRole('button', { name: /^模型/ }).first().click()
await page.locator('.model-guide').waitFor()
await page.waitForFunction(() => document.querySelectorAll('.model-guide-item').length > 0 && !/正在检查/.test(document.querySelector('.model-guide-head')?.innerText || ''), null, { timeout: 15000 }).catch(() => {})
await sleep(1500) // 等一键下载 plan / 硬件行等异步渲染稳定

// ---- 关掉可能弹出的导览气泡 ----
await dismissTour('导航后')
await sleep(500)

// ---- 运行时数据（静态复刻的数据来源）----
const data = await page.evaluate(async () => {
  const status = await window.too.tuling({ type: 'model-status' }).catch(e => ({ ok: false, error: String(e) }))
  const plan = await window.too.tuling({ type: 'model-download', action: 'plan' }).catch(e => ({ ok: false, error: String(e) }))
  return {
    modelStatus: status.ok ? { files: status.files, hardware: status.hardware, chatModel: status.chatModel } : status,
    plan: plan.ok ? { download: plan.download, downloading: plan.state?.downloading ?? null } : plan,
  }
})
console.log('model-status:', JSON.stringify(data.modelStatus)?.slice(0, 2000))
console.log('plan:', JSON.stringify(data.plan)?.slice(0, 2000))

// ---- 关键元素几何与文案 ----
const geometry = await page.evaluate(() => {
  const rect = sel => {
    const el = document.querySelector(sel)
    if (!el) return null
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }
  }
  const all = sel => [...document.querySelectorAll(sel)].map(el => {
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2), text: (el.innerText || '').trim().slice(0, 500) }
  })
  const style = (sel, props) => {
    const el = document.querySelector(sel)
    if (!el) return null
    const cs = getComputedStyle(el)
    return Object.fromEntries(props.map(p => [p, cs[p]]))
  }
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    rects: {
      appbar: rect('.appbar'), wordmark: rect('.appbar .wordmark'), wordmarkImg: rect('.appbar .wordmark img'), wordmarkDot: rect('.appbar .wordmark i'),
      breadcrumb: rect('.studio-breadcrumb'), workspaceTitle: rect('#workspace-title'),
      workspaceActions: rect('#workspace-actions'), appbarTools: rect('.appbar-tools'),
      tour: rect('.tour-replay'), appearance: rect('.appearance-control'), status: rect('.appbar-tools .status-button'),
      sidebar: rect('.studio-sidebar'), sidebarNav: rect('.studio-sidebar nav'),
      sidebarBottom: rect('.studio-sidebar-bottom'),
      settingsPage: rect('.settings-page'), settingsNav: rect('.settings-nav'), settingsContent: rect('.settings-content'),
      settingsSection: rect('.settings-content > section'), settingsHeader: rect('.settings-content header'),
      settingsCard: rect('.settings-content .settings-card'), modelGuide: rect('.model-guide'),
      modelGuideHead: rect('.model-guide-head'), modelDownload: rect('.model-download'),
      modelDownloadMain: rect('.model-download-main'), modelManual: rect('.model-guide-manual'),
      modelDrop: rect('.model-guide-drop'), modelDir: rect('.model-guide-dir'), settingsMore: rect('.settings-more'),
      footer: rect('.app-footer'),
    },
    navButtons: all('.settings-nav button'),
    sidebarButtons: all('.studio-sidebar button'),
    items: all('.model-guide-item'),
    itemHeads: all('.model-guide-item h4'),
    itemParts: all('.model-guide-item p, .model-guide-item dl, .model-guide-links'),
    headText: document.querySelector('.model-guide-head')?.innerText || '',
    headerText: document.querySelector('.settings-content header')?.innerText || '',
    downloadText: document.querySelector('.model-download')?.innerText || '',
    dropText: document.querySelector('.model-guide-drop')?.innerText || '',
    manualSummary: document.querySelector('.model-guide-manual summary')?.innerText || '',
    moreSummary: document.querySelector('.settings-more summary')?.innerText || '',
    styles: {
      h1: style('.settings-nav h1', ['fontSize', 'fontWeight', 'letterSpacing', 'lineHeight', 'color', 'fontFamily', 'margin']),
      h2: style('.settings-content header h2', ['fontSize', 'fontWeight', 'letterSpacing', 'lineHeight', 'color', 'fontFamily', 'margin']),
      headerP: style('.settings-content header p', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'fontFamily', 'margin']),
      navStrong: style('.settings-nav button strong', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      navSmall: style('.settings-nav button small', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      navButton: style('.settings-nav button', ['minHeight', 'padding', 'gap', 'borderRadius', 'color', 'justifyContent']),
      headStrong: style('.model-guide-head strong', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      headSmall: style('.model-guide-head small', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      dl: style('.model-guide-item dl', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'gridTemplateColumns', 'gap']),
      dd: style('.model-guide-item dd', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'wordBreak', 'margin']),
      dt: style('.model-guide-item dt', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      h4: style('.model-guide-item h4', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'gap', 'margin']),
      badge: style('.model-guide-item h4 span', ['fontSize', 'fontWeight', 'padding', 'borderRadius', 'color', 'backgroundColor', 'lineHeight']),
      itemP: style('.model-guide-item p', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin']),
      noteP: style('.model-guide-item p.model-guide-note', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'margin']),
      links: style('.model-guide-links a', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'gap']),
      linksDiv: style('.model-guide-links', ['gap', 'marginTop']),
      body: style('body', ['fontSize', 'lineHeight', 'fontFamily', 'backgroundColor', 'color']),
      appbar: style('.appbar', ['backgroundColor', 'borderBottom', 'padding', 'gap', 'height']),
      card: style('.settings-card', ['backgroundColor', 'border', 'borderRadius', 'padding']),
      cardH3: style('.settings-card h3', ['fontSize', 'fontWeight', 'margin']),
      moreSummary: style('.settings-more summary', ['fontSize', 'fontWeight', 'lineHeight', 'color']),
      dropStrong: style('.model-guide-drop strong', ['fontSize', 'fontWeight', 'color', 'lineHeight']),
      dropSmall: style('.model-guide-drop small', ['fontSize', 'fontWeight', 'color', 'lineHeight']),
      downloadStrong: style('.model-download-main strong', ['fontSize', 'fontWeight', 'color', 'lineHeight']),
      downloadSmall: style('.model-download-main small', ['fontSize', 'fontWeight', 'color', 'lineHeight']),
      dir: style('.model-guide-dir', ['fontSize', 'fontWeight', 'color', 'lineHeight', 'margin']),
      summary: style('.model-guide-manual summary', ['fontSize', 'fontWeight', 'color', 'lineHeight', 'padding']),
      navItem: style('.studio-sidebar .nav-item', ['fontSize', 'fontWeight', 'color', 'minHeight', 'padding', 'gap', 'borderRadius']),
      navItemSpan: style('.studio-sidebar .nav-item span', ['fontSize', 'fontWeight', 'color', 'lineHeight']),
      sideBtn: style('.studio-sidebar-bottom button', ['fontSize', 'fontWeight', 'color', 'minHeight', 'padding', 'gap']),
    },
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/reference-geometry.json`, JSON.stringify({ data, geometry }, null, 2))
console.log('geometry saved')

// ---- 参考截图（设备像素 = 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/settings-models-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/settings-models-dark.png')
await browser.close().catch(() => {})
process.exit(0)
