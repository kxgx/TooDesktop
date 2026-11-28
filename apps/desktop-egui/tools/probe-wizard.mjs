// 一次性探针：确认首启向导是否触发、视口/主题、关键节点文本。
import { chromium } from 'playwright-core'

const port = process.env.TOO_CDP_PORT || '9341'
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
for (const c of browser.contexts()) for (const p of c.pages()) {
  const info = await p.evaluate(() => ({
    url: location.href,
    w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
    theme: document.documentElement.dataset.theme || '',
    wizard: !!document.querySelector('.setup-wizard'),
    head: document.querySelector('.setup-head')?.innerText?.trim(),
    card: document.querySelector('.setup-card')?.innerText?.trim()?.slice(0, 400),
    hw: document.querySelector('.setup-hw')?.innerText?.trim(),
    stepStates: [...document.querySelectorAll('.setup-steps li')].map(li => li.dataset.state),
    selected: [...document.querySelectorAll('.tuling-way button')].map(b => [b.innerText.trim(), b.getAttribute('aria-pressed')]),
    foot: document.querySelector('.setup-foot')?.innerText?.trim(),
    body: document.querySelector('.setup-body')?.getBoundingClientRect().toJSON(),
  })).catch(e => ({ error: String(e) }))
  console.log(JSON.stringify(info, null, 1))
}
await browser.close().catch(() => {})
process.exit(0)
