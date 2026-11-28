// 探针：导航到聊天页并打印 DOM 状态（供 capture-reference-chat.mjs 开发用）。
import { chromium } from 'playwright-core'
const browser = await chromium.connectOverCDP('http://127.0.0.1:9334')
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('no main window'); process.exit(1) }
const sleep = ms => new Promise(r => setTimeout(r, ms))

// 导航：聊天
const nav = page.locator('.studio-sidebar').getByRole('button', { name: /^聊天/ }).first()
if (await nav.count()) { await nav.click(); console.log('已点击侧栏「聊天」') }
await page.locator('.tuling-page').waitFor({ timeout: 15000 }).catch(() => console.log('没有 .tuling-page'))
await sleep(1200)

const dump = await page.evaluate(() => {
  const rect = sel => {
    const el = document.querySelector(sel)
    if (!el) return null
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }
  }
  const all = sel => [...document.querySelectorAll(sel)].map(el => {
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2), text: (el.innerText || '').trim().slice(0, 300), cls: el.className?.toString?.().slice(0, 120) }
  })
  return {
    page: rect('.tuling-page'),
    stage: rect('.tuling-stage'),
    stageHtml: document.querySelector('.tuling-stage')?.innerHTML.slice(0, 3000) || null,
    chat: rect('.tuling-chat'),
    chatHeader: rect('.tuling-chat > *:first-child'),
    headerText: document.querySelector('.tuling-chat')?.innerText?.slice(0, 1500) || null,
    messagesText: document.querySelector('.tuling-messages')?.innerText?.slice(0, 3000) || null,
    bubbles: all('.tuling-bubble, .tuling-message, .tuling-messages > *'),
    composerText: document.querySelector('.tuling-composer')?.innerText?.slice(0, 500) || null,
    composerBox: rect('.tuling-composer-box'),
    textarea: (() => { const t = document.querySelector('.tuling-composer textarea'); return t ? { placeholder: t.placeholder, value: t.value, rect: (r => ({ x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }))(t.getBoundingClientRect()) } : null })(),
    status: rect('.tuling-status'), statusText: document.querySelector('.tuling-status')?.innerText || null,
    subtitle: rect('.tuling-subtitle'), subtitleText: document.querySelector('.tuling-subtitle')?.innerText || null,
    dock: rect('.tuling-dock'), dockText: document.querySelector('.tuling-dock')?.innerText || null,
    empty: rect('.tuling-empty'), setup: rect('.tuling-setup'), setupBar: rect('.tuling-setup-bar'),
    footer: rect('.app-footer'), footerText: document.querySelector('.app-footer')?.innerText || null,
    images: [...document.querySelectorAll('.tuling-stage img, .tuling-stage video, .tuling-avatar img')].map(el => ({ tag: el.tagName, src: (el.currentSrc || el.src || '').slice(0, 200), cls: el.className?.toString?.().slice(0, 80), rect: (r => ({ x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }))(el.getBoundingClientRect()) })),
  }
})
console.log(JSON.stringify(dump, null, 2))
await browser.close().catch(() => {})
