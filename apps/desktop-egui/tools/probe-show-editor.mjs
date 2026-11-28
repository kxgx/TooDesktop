import { chromium } from 'playwright-core'
const port = process.env.TOO_CDP_PORT || '9341'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  const kind = await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '')
  console.log('page', await p.title(), kind)
  if (kind === 'main') page = p
}
if (!page) { console.error('no main'); process.exit(1) }
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport', vp)
console.log('theme', await page.evaluate(() => document.documentElement.dataset.theme))
console.log('sidebar', await page.evaluate(() => [...document.querySelectorAll('.studio-sidebar .nav-item')].map(b => ({ title: b.getAttribute('title'), text: b.innerText }))))
console.log('appbar', await page.evaluate(() => document.querySelector('.appbar')?.outerHTML?.slice(0, 1500)))
console.log('dialogs', await page.evaluate(() => [...document.querySelectorAll('[role=dialog],.modal,.new-event-dialog')].map(e => e.className + ':' + e.innerText.slice(0, 80))))
console.log('tour', await page.evaluate(() => document.querySelector('.guided-tour')?.outerHTML?.slice(0, 500)))
await browser.close().catch(() => {})
process.exit(0)
