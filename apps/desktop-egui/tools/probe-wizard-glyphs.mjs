// 探针：字标逐字符客户区矩形（Chromium 的字形原点）+ 硬件行逐字符位置。
import { chromium } from 'playwright-core'
const port = process.env.TOO_CDP_PORT || '9351'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => !!document.querySelector('.setup-wizard')).catch(() => false)) page = p
}
if (!page) { console.error('no wizard page'); process.exit(1) }
const out = await page.evaluate(() => {
  const span = document.querySelector('.setup-head .wordmark span')
  const tn = span.firstChild
  const chars = []
  for (let i = 0; i < tn.textContent.length; i++) {
    const r = document.createRange(); r.setStart(tn, i); r.setEnd(tn, i + 1)
    const b = r.getBoundingClientRect()
    chars.push({ ch: tn.textContent[i], x: +b.x.toFixed(3), y: +b.y.toFixed(3), w: +b.width.toFixed(3) })
  }
  const hw = document.querySelector('.setup-hw')
  const hwChars = []
  for (const node of hw.childNodes) {
    if (node.nodeType !== 3) continue
    const t = node.textContent
    if (!t.trim()) continue
    const seg = []
    for (let i = 0; i < t.length; i++) {
      const r = document.createRange(); r.setStart(node, i); r.setEnd(node, i + 1)
      const b = r.getBoundingClientRect()
      seg.push({ ch: t[i], x: +b.x.toFixed(3), w: +b.width.toFixed(3) })
    }
    hwChars.push({ text: t, seg })
  }
  return { wordmark: { chars, rect: span.getBoundingClientRect().toJSON(), font: getComputedStyle(span).font }, hwChars }
})
console.log(JSON.stringify(out, null, 1))
await browser.close().catch(() => {})
process.exit(0)
