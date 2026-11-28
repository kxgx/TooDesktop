// 探针：首启向导关键文本的实际平台字体（CDP CSS.getPlatformFontsForNode）与计算字体。
import { chromium } from 'playwright-core'

const port = process.env.TOO_CDP_PORT || '9341'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => !!document.querySelector('.setup-wizard')).catch(() => false)) page = p
}
if (!page) { console.error('no wizard page'); process.exit(1) }
const cdp = await page.context().newCDPSession(page)
await cdp.send('DOM.enable')
await cdp.send('CSS.enable')
const { root } = await cdp.send('DOM.getDocument', { depth: -1 })
const sels = ['.setup-head .wordmark span', '.setup-card h1', '.setup-card header p', '.setup-step-mark', '.setup-step-name', '.setup-hw', '.setup-foot .text-button', '.setup-foot .primary', '.tuling-way button.selected strong', '.tuling-way button.selected small']
for (const sel of sels) {
  const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: sel })
  if (!nodeId) { console.log(sel, 'NOT FOUND'); continue }
  const fonts = await cdp.send('CSS.getPlatformFontsForNode', { nodeId })
  const family = await cdp.send('CSS.getComputedStyleForNode', { nodeId })
  const ff = Object.fromEntries(family.computedStyle.filter(p => ['font-family', 'font-weight', 'font-size', 'line-height', 'letter-spacing'].includes(p.name)).map(p => [p.name, p.value]))
  console.log(sel, JSON.stringify({ fonts: fonts.fonts, ff }))
}
await browser.close().catch(() => {})
process.exit(0)
