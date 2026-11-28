// 采集衣橱屏的「位图化图元」资产：
//  1) 两个活动入口海报卡（听首歌 / 玩个小游戏）：图像 + CSS 渐变遮罩 + 圆角边框的合成位图
//     （采集时隐藏卡片内文字；文字由 Skia 单独绘制，见 wardrobe.rs）。
//  2) 舞台三维视图：WebGL 实时动画，静态复刻需要一帧位图（取参考图同一帧的区域）。
//
// 前置：与 capture-reference-wardrobe.mjs 相同（原生 125%、深色、1600×1000）。
// 输出：apps/desktop-egui/assets/wardrobe/{stage,portal-music,portal-game}.png
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'
import { execFileSync } from 'node:child_process'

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

async function dismissTour() {
  for (let i = 0; i < 5; i++) {
    const state = await page.evaluate(() => {
      const root = document.querySelector('.guided-tour')
      if (!root || root.dataset.hidden === 'true') return 'none'
      const btn = [...root.querySelectorAll('.guided-tour-bubble button')].find(b => /跳过|关闭/.test(b.innerText))
      if (btn) { btn.click(); return 'clicked' }
      return 'no-button'
    })
    if (state === 'none') return
    await page.keyboard.press('Escape').catch(() => {})
    await sleep(300)
  }
}

await dismissTour()
// 原生 125% 检查
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25:', vp)
  process.exit(1)
}
await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
await sleep(300)

// 深色 + 衣橱页 + 衬衣
if ((await page.evaluate(() => document.documentElement.dataset.theme)) !== 'dark') {
  await page.locator('.studio-sidebar').getByRole('button', { name: /^设置/ }).first().click()
  await page.locator('.settings-nav').waitFor()
  await dismissTour()
  const control = page.locator('.appearance-control select')
  if (await control.count()) await control.selectOption('dark')
  await sleep(500)
}
await page.locator('.studio-sidebar').getByRole('button', { name: /^角色/ }).first().click()
await page.locator('.character-showroom').waitFor()
await dismissTour()
await page.waitForFunction(() => {
  const s = document.querySelector('.character-stage')
  return s && ['ready', 'error'].includes(s.dataset.state)
}, null, { timeout: 20000 }).catch(() => {})
await sleep(1800)

const state = await page.evaluate(() => ({
  page: document.querySelector('.character-showroom') ? 'wardrobe' : 'other',
  theme: document.documentElement.dataset.theme,
  drawer: document.querySelector('.character-showroom')?.dataset.drawerOpen,
  stage: document.querySelector('.character-stage')?.dataset.state,
  reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
}))
console.log('state:', JSON.stringify(state))
if (state.page !== 'wardrobe' || state.theme !== 'dark' || state.drawer !== 'true') { console.error('状态不符'); process.exit(2) }

// ---- 隐藏入口卡文字后整屏截图（设备像素 2000×1250）----
const hidden = await page.evaluate(() => {
  const nodes = [...document.querySelectorAll('.wardrobe-portal > span')]
  nodes.forEach(n => { n.dataset.prevVisibility = n.style.visibility; n.style.visibility = 'hidden' })
  return nodes.length
})
console.log('hidden portal spans:', hidden)
await sleep(300)
const shot = await cdp.send('Page.captureScreenshot', { format: 'png', fromSurface: true, captureBeyondViewport: false })
mkdirSync(`${repo}/apps/desktop-egui/out`, { recursive: true })
writeFileSync(`${repo}/apps/desktop-egui/out/wardrobe-notext.png`, Buffer.from(shot.data, 'base64'))
await page.evaluate(() => {
  for (const n of document.querySelectorAll('.wardrobe-portal > span')) {
    n.style.visibility = n.dataset.prevVisibility || ''
    delete n.dataset.prevVisibility
  }
})
console.log('notext screenshot saved')

// ---- 从整屏截图裁资产（用 PIL：浮点设备坐标按整像素外扩 1px）----
const portals = await page.evaluate(() =>
  [...document.querySelectorAll('.wardrobe-portal')].map(el => {
    const r = el.getBoundingClientRect()
    return { x: r.x, y: r.y, w: r.width, h: r.height }
  }))
console.log('portals:', JSON.stringify(portals))
const plan = portals.map((r, i) => {
  const dpr = 1.25
  const x0 = Math.round(r.x * dpr) - 1
  const y0 = Math.round(r.y * dpr) - 1
  const x1 = Math.round((r.x + r.w) * dpr) + 1
  const y1 = Math.round((r.y + r.h) * dpr) + 1
  return { name: i === 0 ? 'portal-music' : 'portal-game', crop: [x0, y0, x1, y1] }
})
console.log('crop plan:', JSON.stringify(plan))
const py = `
import json, sys
from PIL import Image
im = Image.open(r'${repo}/apps/desktop-egui/out/wardrobe-notext.png').convert('RGBA')
plan = json.loads(sys.argv[1])
for item in plan:
    x0, y0, x1, y1 = item['crop']
    im.crop((x0, y0, x1, y1)).save(r'${repo}/apps/desktop-egui/assets/wardrobe/' + item['name'] + '.png', optimize=True)
    print(item['name'], x1 - x0, y1 - y0, (x0 / 1.25, y0 / 1.25, (x1 - x0) / 1.25, (y1 - y0) / 1.25))
`
const pyOut = execFileSync('python', ['-c', py, JSON.stringify(plan)], { encoding: 'utf8' })
console.log(pyOut)
await browser.close().catch(() => {})
process.exit(0)
