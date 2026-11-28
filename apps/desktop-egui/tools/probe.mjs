// 快速探针：CDP 连上 TooDesktop 主窗口，打印视口/主题/页面状态。
import { chromium } from 'playwright-core'
const browser = await chromium.connectOverCDP('http://127.0.0.1:9334')
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('no main window'); process.exit(1) }
const state = await page.evaluate(() => ({
  viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
  theme: document.documentElement.dataset.theme || '',
  title: document.title,
  bodyClass: document.body.className,
  hasAppShell: !!document.querySelector('.app-shell'),
  hasWizard: !!document.querySelector('.setup-wizard, .setup-head'),
  hasLoading: !!document.querySelector('.loading'),
  loadingText: document.querySelector('.loading')?.innerText || '',
  navActive: document.querySelector('.studio-sidebar .nav-item.active')?.innerText || '',
  settingsSection: document.querySelector('.settings-nav button.active')?.innerText || '',
  envTitlebar: (() => { const d = document.createElement('div'); d.style.paddingRight = 'calc(100vw - env(titlebar-area-width,100vw) - env(titlebar-area-x,0px) + 12px)'; document.body.appendChild(d); const v = getComputedStyle(d).paddingRight; d.remove(); return v })(),
  modelGuide: document.querySelector('.model-guide')?.innerText?.slice(0, 500) || null,
}))
console.log(JSON.stringify(state, null, 2))
await browser.close().catch(() => {})
