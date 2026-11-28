// 探测原版悬浮球采集环境：主窗口状态、desktop.player、布局/显示器、outfit 应用。
// 前置：独立实例 `electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9362 <TooDesktop repo>`
// 用法：node tools/probe-floating-ball.mjs [--apply]
import { chromium } from 'playwright-core'

const port = process.env.TOO_CDP_PORT || '9362'
const apply = process.argv.includes('--apply')
const sleep = ms => new Promise(r => setTimeout(r, ms))
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
const pages = browser.contexts().flatMap(c => c.pages())
console.log('pages:', pages.length)
for (const p of pages) console.log(' -', p.url().slice(-60), await p.title())
let page
for (const p of pages) {
  const kind = await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '')
  console.log('surface of', p.url().slice(-40), '=', kind)
  if (kind === 'main') page = p
}
if (!page) { console.error('no main page'); process.exit(1) }
page.setDefaultTimeout(25000)
const before = await page.evaluate(async () => {
  const out = { theme: document.documentElement.dataset.theme || '', dpr: devicePixelRatio, inner: [innerWidth, innerHeight], player: !!document.querySelector('.desktop-player'), shell: !!document.querySelector('.app-shell'), wizard: !!document.querySelector('.setup-wizard') }
  try { const r = await window.too.request({ type: 'desktop.interaction.status' }); out.status = r.ok ? { outfitId: r.data?.outfitId, outfitName: r.data?.outfitName, widget: r.data?.widget, phase: r.data?.phase } : r }
  catch (e) { out.status = String(e) }
  try { const r = await window.too.request({ type: 'snapshot' }); out.snapshot = r.ok ? { displays: r.data?.displays, desktop: { activeMode: r.data?.desktop?.activeMode, current: r.data?.desktop?.profiles?.tuling?.current } } : r }
  catch (e) { out.snapshot = String(e) }
  return out
})
console.log(JSON.stringify(before, null, 1))
if (apply) {
  const primary = before.snapshot?.displays?.find?.(d => d.primary)?.id
  const result = await page.evaluate(async ({ primary }) => {
    const out = {}
    try { out.apply = await window.too.request({ type: 'desktop.outfit.apply', outfitId: 'shirt-v1', target: { scope: 'single', displayId: primary } }) } catch (e) { out.apply = String(e) }
    await new Promise(r => setTimeout(r, 2500))
    try { const r = await window.too.request({ type: 'desktop.interaction.status' }); out.status = r.ok ? { outfitId: r.data?.outfitId, outfitName: r.data?.outfitName, widget: r.data?.widget, phase: r.data?.phase, items: r.data?.items?.length } : r } catch (e) { out.status = String(e) }
    try { const r = await window.too.request({ type: 'snapshot' }); out.desktop = r.ok ? { activeMode: r.data?.desktop?.activeMode, current: r.data?.desktop?.profiles?.tuling?.current, selected: r.data?.desktop?.selectedOutfitId } : r } catch (e) { out.desktop = String(e) }
    return out
  }, { primary })
  console.log(JSON.stringify(result, null, 1))
  await sleep(1500)
}
await browser.close().catch(() => {})
process.exit(0)
