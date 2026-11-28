// 探针：当前页面长什么样（首启向导意外消失时用）。
import { chromium } from 'playwright-core'
const port = process.env.TOO_CDP_PORT || '9341'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) page = p
const info = await page.evaluate(() => ({
  body: document.body.innerText.slice(0, 800),
  rootChildren: [...document.getElementById('root').children].map(e => e.className || e.tagName),
  loading: !!document.querySelector('.loading'),
  shell: !!document.querySelector('.app-shell'),
}))
console.log(JSON.stringify(info, null, 1))
await page.screenshot({ path: 'apps/desktop-egui/out/wizard-probe-after.png', scale: 'device' })
await browser.close().catch(() => {})
process.exit(0)
