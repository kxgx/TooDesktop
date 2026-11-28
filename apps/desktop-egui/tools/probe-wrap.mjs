// 探针：测试 window.too.tuling 是否可包装（种子示例对话数据的可行性）。
import { chromium } from 'playwright-core'
const browser = await chromium.connectOverCDP('http://127.0.0.1:9334')
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('no main window'); process.exit(1) }
const out = await page.evaluate(() => {
  const results = {}
  try {
    const orig = window.too.tuling
    window.too.tuling = (c) => orig(c)
    results.assign = window.too.tuling !== orig ? 'ok (wrapped)' : 'silent-fail (same ref)'
    window.too.tuling = orig
  } catch (e) { results.assign = 'fail: ' + String(e) }
  try {
    Object.defineProperty(window, '__probe', { value: 1, configurable: true })
    results.define = 'ok'
  } catch (e) { results.define = 'fail: ' + String(e) }
  results.descriptors = (() => {
    const d = Object.getOwnPropertyDescriptor(window, 'too')
    return d ? { configurable: d.configurable, writable: d.writable, hasGetter: !!d.get, hasSet: !!d.set } : 'none'
  })()
  return results
})
console.log(JSON.stringify(out, null, 2))
await browser.close().catch(() => {})
