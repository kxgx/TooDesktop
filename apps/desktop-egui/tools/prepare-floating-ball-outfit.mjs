// 给独立数据目录准备一套可用的「桌面装扮」：导入一张样例图并加入 shirt-v1，再应用到桌面。
// 用法：node tools/prepare-floating-ball-outfit.mjs
import { chromium } from 'playwright-core'

const port = process.env.TOO_CDP_PORT || '9362'
const sample = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust/apps/desktop-egui/out/floating-ball-media/sample-0.png'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) {
  if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
}
if (!page) { console.error('no main page'); process.exit(1) }
page.setDefaultTimeout(60000)
const result = await page.evaluate(async ({ sample }) => {
  const out = {}
  try {
    const snapshot = await window.too.request({ type: 'snapshot' })
    out.primary = snapshot.data?.displays?.find?.(d => d.primary)?.id
  } catch (e) { out.snapshotError = String(e) }
  let assets = []
  try { const r = await window.too.request({ type: 'assets.import', purpose: 'wallpaper', paths: [sample] }); out.import = r; assets = r.ok ? (Array.isArray(r.data) ? r.data : [r.data]) : [] } catch (e) { out.import = String(e) }
  const ids = assets.map(a => a?.id).filter(Boolean)
  out.assetIds = ids
  if (ids.length) {
    try { out.add = await window.too.request({ type: 'desktop.library.add', assetIds: ids, outfitId: 'shirt-v1' }) } catch (e) { out.add = String(e) }
    try { out.apply = await window.too.request({ type: 'desktop.outfit.apply', outfitId: 'shirt-v1', target: { scope: 'single', displayId: out.primary } }) } catch (e) { out.apply = String(e) }
    await new Promise(r => setTimeout(r, 2500))
    try { const r = await window.too.request({ type: 'desktop.interaction.status' }); out.status = r.ok ? { outfitId: r.data?.outfitId, outfitName: r.data?.outfitName, dailies: r.data?.dailies?.length, widget: r.data?.widget, phase: r.data?.phase } : r } catch (e) { out.status = String(e) }
  }
  return out
}, { sample })
console.log(JSON.stringify(result, null, 1))
await browser.close().catch(() => {})
process.exit(0)
