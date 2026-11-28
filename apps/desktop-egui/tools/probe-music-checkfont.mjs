// 探查音乐模式弹窗里 checkbox 的 ::after「✓」实际使用的平台字体/字重
// （Chromium 的符号字形回退；参考图里对勾明显比 TooDesktopSans/普通 Segoe UI Symbol 粗）。
import { chromium } from 'playwright-core'
const sleep = ms => new Promise(r => setTimeout(r, ms))
const browser = await chromium.connectOverCDP('http://127.0.0.1:9355')
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
}
if (!page) { console.error('no main'); process.exit(1) }
page.setDefaultTimeout(25000)
const cdp = await page.context().newCDPSession(page)
await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] })
// 深色（localStorage 独立 profile）
await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; document.documentElement.style.colorScheme = 'dark' })
await sleep(300)
// 角色页
await page.locator('.studio-sidebar').getByRole('button', { name: /^角色/ }).first().click()
await page.locator('.character-showroom').waitFor({ timeout: 20000 })
await sleep(2500)
await page.locator('.desktop-music-button').click()
await page.locator('dialog.music-panel[open]').waitFor({ timeout: 20000 })
await sleep(800)

await cdp.send('DOM.enable'); await cdp.send('CSS.enable')
const { root } = await cdp.send('DOM.getDocument', { depth: -1, pierce: true })
const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: 'dialog.music-panel input[type=checkbox]' })
const described = await cdp.send('DOM.describeNode', { nodeId, depth: 0 })
console.log('input node:', described.node.nodeName, described.node.attributes, 'pseudo:', JSON.stringify(described.node.pseudoElements))
for (const pe of described.node.pseudoElements || []) {
  const fonts = await cdp.send('CSS.getPlatformFontsForNode', { nodeId: pe.nodeId }).catch(e => ({ error: String(e) }))
  console.log('pseudo', pe.pseudoType, JSON.stringify(fonts))
  const st = await cdp.send('CSS.getComputedStyleForNode', { nodeId: pe.nodeId }).catch(e => ({ error: String(e) }))
  const keep = ['content', 'font-family', 'font-size', 'font-weight', 'font-synthesis', 'line-height', 'color']
  console.log('style', JSON.stringify((st.computedStyle || []).filter(x => keep.includes(x.name))))
}
// 同时把页面里 checkbox 放大截图，和参考图对照
const box = await page.locator('dialog.music-panel input[type=checkbox]').boundingBox()
console.log('box', box)
await page.screenshot({ path: 'C:/Users/26959/文档/部署测试/TooDesktop-Rust/apps/desktop-egui/out/probe-live.png', clip: { x: box.x - 2, y: box.y - 2, width: box.width + 4, height: box.height + 4 } })
// 实验：同一文档里放 '✓' 各种字重/合成开关，读取平台字体
const exp = await page.evaluate(() => {
  const wrap = document.createElement('div')
  wrap.id = 'font-experiment'
  wrap.style.cssText = 'position:fixed;left:0;top:0;background:#000;color:#fff;z-index:99999;font-family:inherit;font-size:13px;line-height:13px;padding:4px'
  const cases = [
    ['w800', 'font-weight:800;font-synthesis:none'],
    ['w800syn', 'font-weight:800;font-synthesis:auto'],
    ['w400', 'font-weight:400;font-synthesis:none'],
  ]
  for (const [id, css] of cases) { const s = document.createElement('span'); s.id = id; s.textContent = '✓'; s.style.cssText = css; s.style.display = 'block'; wrap.appendChild(s) }
  document.body.appendChild(wrap)
  return [...wrap.children].map(el => ({ id: el.id, w: el.getBoundingClientRect().width, h: el.getBoundingClientRect().height, fs: getComputedStyle(el).fontSize, fw: getComputedStyle(el).fontWeight, syn: getComputedStyle(el).fontSynthesis }))
})
console.log('experiment', JSON.stringify(exp))
for (const id of ['w800', 'w800syn', 'w400']) {
  const q = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: '#' + id }).catch(() => ({}))
  if (q.nodeId) {
    const fonts = await cdp.send('CSS.getPlatformFontsForNode', { nodeId: q.nodeId }).catch(e => ({ error: String(e) }))
    console.log('exp font', id, JSON.stringify(fonts))
  }
}
await page.screenshot({ path: 'C:/Users/26959/文档/部署测试/TooDesktop-Rust/apps/desktop-egui/out/probe-fontexp.png', clip: { x: 0, y: 0, width: 120, height: 70 } })
await cdp.send('Emulation.setEmulatedMedia', { features: [] }).catch(() => {})
await browser.close().catch(() => {})
process.exit(0)
