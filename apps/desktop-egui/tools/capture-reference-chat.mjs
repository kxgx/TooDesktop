// 采集 Electron 原版「主窗口聊天页」参考截图（Playwright over CDP，同 capture-reference.mjs 的驱动方式）。
//
// 前置：
//   1. electron.exe --no-sandbox --remote-debugging-port=9334 "<repo>"（清除 ELECTRON_RUN_AS_NODE）
//   2. Win32 把主窗口客户区调到 2000×1250 物理（1600×1000 CSS @ 125% DPI）
// 然后：node apps/desktop-egui/tools/capture-reference-chat.mjs
//
// 与样板屏（capture-reference.mjs）的差异：
//   聊天页的示例对话数据经 DOM 注入种子（本机未配置对话模型，无法真实产生回复）。
//   注入的行完全复刻 tuling-chat.tsx 的 React 输出结构（tuling-row/tuling-bubble/tuling-avatar/
//   tuling-time/tuling-setup-bar + 复制按钮占位），行文排版仍由 Blink 按 tuling-chat.css 计算，
//   因此气泡/头像/换行几何与原版组件渲染一致。种子内容见 seedConversation()。
//
// 输出：
//   docs/pixel-ref/chat-dark.png                     2000×1250 设备像素
//   apps/desktop-egui/out/reference-geometry-chat.json 聊天页几何/文案/样式实测
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const port = process.env.TOO_CDP_PORT || '9334'
const sleep = ms => new Promise(r => setTimeout(r, ms))

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.error('找不到 TooDesktop 主窗口'); process.exit(1) }
page.setDefaultTimeout(15000)

// ---- 视口必须是 1600×1000 CSS @ 125%（物理 2000×1250）----
const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('viewport:', vp)
if (vp.w !== 1600 || vp.h !== 1000 || Math.abs(vp.dpr - 1.25) > 0.01) {
  console.error('视口不是 1600×1000@1.25，请先用 Win32 调整窗口客户区'); process.exit(1)
}

// ---- 首次启动向导：跳过，稍后设置 ----
const skip = page.getByRole('button', { name: '跳过，稍后设置' })
if (await skip.count()) {
  console.log('跳过首次启动向导')
  await skip.first().click()
  await page.locator('.app-shell').waitFor({ timeout: 15000 })
  await sleep(800)
}

// ---- 深色主题（参考图为深色）----
const resolved = await page.evaluate(() => document.documentElement.dataset.theme || '')
if (resolved !== 'dark') {
  await page.locator('.appearance-control select').selectOption('dark')
  await sleep(500)
  console.log('主题切换:', resolved, '->', await page.evaluate(() => document.documentElement.dataset.theme || ''))
}

// ---- 关掉导览气泡 ----
async function dismissTour(where) {
  for (let i = 0; i < 4; i++) {
    const visible = await page.evaluate(() => {
      const root = document.querySelector('.guided-tour')
      if (!root || root.dataset.hidden === 'true') return false
      const bubble = root.querySelector('.guided-tour-bubble')
      const btn = [...root.querySelectorAll('.guided-tour-bubble button')].find(b => /跳过|关闭/.test(b.innerText))
      if (btn) { btn.click(); return 'clicked:' + btn.innerText }
      return bubble ? 'no-button' : true
    })
    if (!visible) break
    console.log(`关闭导览气泡(${where}):`, visible)
    await page.keyboard.press('Escape').catch(() => {})
    await sleep(400)
  }
}

// ---- 导航：聊天 ----
await dismissTour('导航前')
await page.locator('.studio-sidebar').getByRole('button', { name: /^聊天/ }).first().click()
await page.locator('.tuling-page').waitFor()
await dismissTour('聊天页')
await sleep(800)

// ---- 示例对话数据种子（DOM 注入，结构复刻 tuling-chat.tsx 渲染输出）----
// 消息内容为静态示例；时间标签用「今天 09:20 / 今天 10:05」两组（>5 分钟间隔分组）。
const seeded = await page.evaluate(() => {
  const list = document.querySelector('.tuling-messages')
  if (!list) return { ok: false, reason: 'no .tuling-messages' }
  // 头像 = 内置角色占位立绘（character-art.ts placeholderFigure：无服装图时的中性灰人形 SVG）。
  const figure = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="600" height="1360" viewBox="0 0 600 1360"><g fill="#c9b8c4" fill-opacity="0.55"><circle cx="300" cy="230" r="150"/><rect x="130" y="420" width="340" height="520" rx="90"/><rect x="190" y="900" width="90" height="420" rx="40"/><rect x="320" y="900" width="90" height="420" rx="40"/></g></svg>')
  const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
  const copySvg = '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="lucide lucide-copy" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>'
  const rows = [
    { kind: 'time', label: '今天 09:20' },
    { kind: 'msg', role: 'assistant', text: '早上好呀！今天想做点什么？' },
    { kind: 'msg', role: 'user', text: '陪我聊聊吧，今天有点累。' },
    { kind: 'msg', role: 'assistant', text: '好呀，我在呢。' },
    { kind: 'msg', role: 'assistant', text: '发生什么了？跟我说说吧，说完可能会轻松一点。' },
    { kind: 'time', label: '今天 10:05' },
    { kind: 'msg', role: 'user', text: '昨天加班到很晚，今天一直没什么精神。' },
    { kind: 'msg', role: 'assistant', text: '辛苦啦。要不要先休息一会儿？我可以放首歌，或者就这样安安静静陪着你。' },
  ]
  // 行的 first 规则与 tuling-chat.tsx 相同：时间分隔或换角色 → first（头像 + margin-top:8px）
  let prevRole, html = ''
  // 缺模型横条（messages.length>0 && setup.items.length>0 时原版渲染）
  html += '<div class="tuling-setup-bar" role="status"><span>尚未配置对话模型。</span><button class="text-button">下载本地模型</button><button class="text-button">自己配置在线服务</button></div>'
  for (const r of rows) {
    if (r.kind === 'time') { html += `<div class="tuling-time">${esc(r.label)}</div>`; prevRole = undefined; continue }
    const first = prevRole !== r.role
    if (r.role === 'assistant') {
      html += `<div class="tuling-row assistant${first ? ' first' : ''}">`
      html += first
        ? `<span class="tuling-avatar" style="background-image:url(&quot;${figure}&quot;)" aria-hidden="true"></span>`
        : '<span class="tuling-avatar-space"></span>'
      html += `<div class="tuling-bubble assistant">${esc(r.text)}</div>`
      html += `<button class="tuling-copy icon-button" title="复制" aria-label="复制这条消息">${copySvg}</button>`
      html += '</div>'
    } else {
      html += `<div class="tuling-row user${first ? ' first' : ''}"><div class="tuling-bubble user">${esc(r.text)}</div></div>`
    }
    prevRole = r.role
  }
  list.innerHTML = html
  return { ok: true, rows: rows.length }
})
console.log('seed:', JSON.stringify(seeded))
await sleep(500)

// ---- 关键元素几何、文案、样式与逐行文本框 ----
const geometry = await page.evaluate(() => {
  const rect = el => {
    if (!el) return null
    const r = el.getBoundingClientRect()
    return { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) }
  }
  const q = sel => rect(document.querySelector(sel))
  const style = (sel, props) => {
    const el = document.querySelector(sel)
    if (!el) return null
    const cs = getComputedStyle(el)
    return Object.fromEntries(props.map(p => [p, cs[p]]))
  }
  // 文本逐行盒（Range.getClientRects：每行一个盒，用于核对换行点）
  const lines = el => {
    if (!el) return []
    const out = []
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
    for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
      const range = document.createRange()
      range.selectNodeContents(tn)
      for (const r of range.getClientRects()) out.push({ text: tn.textContent, x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) })
    }
    return out
  }
  const rows = [...document.querySelectorAll('.tuling-messages > *')].map(el => ({
    cls: el.className?.toString?.() || el.tagName,
    rect: rect(el),
    text: (el.innerText || '').slice(0, 200),
    lines: lines(el),
    children: [...el.children].map(c => ({ cls: c.className?.toString?.() || c.tagName, rect: rect(c), text: (c.innerText || '').slice(0, 120), lines: lines(c) })),
  }))
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    rects: {
      appbar: q('.appbar'), wordmark: q('.appbar .wordmark'), breadcrumb: q('.studio-breadcrumb'),
      workspaceActions: q('#workspace-actions'), appbarTools: q('.appbar-tools'),
      sidebar: q('.studio-sidebar'), sidebarNav: q('.studio-sidebar nav'), sidebarBottom: q('.studio-sidebar-bottom'),
      page: q('.tuling-page'), stage: q('.tuling-stage'),
      status: q('.tuling-status'), statusDot: q('.tuling-status i'),
      dock: q('.tuling-dock'), mic: q('.tuling-mic'), stop: q('.tuling-stop'),
      chat: q('.tuling-chat'), header: q('.tuling-chat header'), who: q('.tuling-who'),
      h2: q('.tuling-who h2'), presence: q('.tuling-presence'), presenceDot: q('.tuling-presence i'),
      permission: q('.tuling-permission-button'),
      settingsBtn: q('.tuling-chat header .icon-button'),
      messages: q('.tuling-messages'),
      composer: q('.tuling-composer'), composerBox: q('.tuling-composer-box'),
      textarea: q('.tuling-composer textarea'), composerMic: q('.tuling-composer-mic'), send: q('.tuling-send'),
      composerSmall: q('.tuling-composer small'),
      setupBar: q('.tuling-setup-bar'),
      footer: q('.app-footer'),
    },
    rows,
    texts: {
      breadcrumb: document.querySelector('.studio-breadcrumb')?.innerText || '',
      h2: document.querySelector('.tuling-who h2')?.innerText || '',
      presence: document.querySelector('.tuling-presence')?.innerText || '',
      permission: document.querySelector('.tuling-permission-button')?.innerText || '',
      status: document.querySelector('.tuling-status')?.innerText || '',
      dock: document.querySelector('.tuling-dock')?.innerText || '',
      composerSmall: document.querySelector('.tuling-composer small')?.innerText || '',
      textareaPlaceholder: document.querySelector('.tuling-composer textarea')?.placeholder || '',
      setupBar: document.querySelector('.tuling-setup-bar')?.innerText || '',
      footer: document.querySelector('.app-footer')?.innerText || '',
    },
    styles: {
      bubble: style('.tuling-bubble', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'backgroundColor', 'padding', 'borderRadius', 'maxWidth', 'whiteSpace', 'wordBreak', 'fontFamily']),
      bubbleUser: style('.tuling-bubble.user', ['backgroundColor', 'color']),
      row: style('.tuling-row', ['gap', 'maxWidth', 'alignItems', 'marginTop']),
      time: style('.tuling-time', ['fontSize', 'fontWeight', 'color', 'margin', 'lineHeight']),
      avatar: style('.tuling-avatar', ['width', 'height', 'borderRadius', 'border', 'backgroundSize', 'backgroundPosition', 'backgroundColor', 'backgroundImage', 'boxSizing']),
      avatarSpace: style('.tuling-avatar-space', ['width', 'height']),
      messages: style('.tuling-messages', ['padding', 'gap', 'display', 'flexDirection', 'overflow']),
      header: style('.tuling-chat header', ['padding', 'gap', 'borderBottom']),
      h2: style('.tuling-who h2', ['fontSize', 'fontWeight', 'lineHeight', 'margin', 'color']),
      presence: style('.tuling-presence', ['fontSize', 'fontWeight', 'color', 'gap', 'lineHeight']),
      presenceDot: style('.tuling-presence i', ['width', 'height', 'backgroundColor', 'borderRadius']),
      permission: style('.tuling-permission-button', ['fontSize', 'fontWeight', 'color', 'padding', 'minHeight', 'borderRadius', 'backgroundColor', 'borderColor', 'gap']),
      status: style('.tuling-status', ['fontSize', 'fontWeight', 'color', 'padding', 'borderRadius', 'backgroundColor', 'gap', 'lineHeight']),
      statusDot: style('.tuling-status i', ['width', 'height', 'backgroundColor', 'borderRadius']),
      dock: style('.tuling-dock', ['padding', 'gap', 'borderRadius', 'backgroundColor']),
      mic: style('.tuling-mic', ['fontSize', 'fontWeight', 'color', 'padding', 'minHeight', 'borderRadius', 'backgroundColor', 'borderColor', 'gap', 'borderWidth']),
      stop: style('.tuling-stop', ['fontSize', 'fontWeight', 'color', 'padding', 'minHeight', 'borderRadius', 'backgroundColor', 'borderColor', 'gap', 'borderWidth']),
      composer: style('.tuling-composer', ['padding', 'gap']),
      composerBox: style('.tuling-composer-box', ['padding', 'gap', 'borderRadius', 'backgroundColor', 'borderColor', 'borderWidth']),
      textarea: style('.tuling-composer textarea', ['fontSize', 'fontWeight', 'lineHeight', 'color', 'padding', 'minHeight', 'maxHeight']),
      send: style('.tuling-send', ['width', 'height', 'backgroundColor', 'color', 'borderColor', 'borderRadius', 'opacity']),
      composerMic: style('.tuling-composer-mic', ['width', 'height', 'color', 'backgroundColor']),
      composerSmall: style('.tuling-composer small', ['fontSize', 'fontWeight', 'color', 'padding', 'lineHeight']),
      setupBar: style('.tuling-setup-bar', ['fontSize', 'fontWeight', 'color', 'padding', 'gap', 'backgroundColor', 'borderBottom']),
      setupBarBtn: style('.tuling-setup-bar .text-button', ['fontSize', 'color', 'padding', 'minHeight']),
      page: style('.tuling-page', ['gridTemplateColumns', 'gap', 'padding', 'backgroundColor']),
      stage: style('.tuling-stage', ['borderRadius', 'backgroundColor']),
      chat: style('.tuling-chat', ['backgroundColor', 'border', 'borderRadius', 'padding']),
      footer: style('.app-footer', ['height', 'padding', 'fontSize', 'color', 'backgroundColor']),
      appbar: style('.appbar', ['height', 'padding', 'gap', 'backgroundColor', 'borderBottom']),
      sidebar: style('.studio-sidebar', ['width', 'padding', 'backgroundColor', 'borderRight']),
      body: style('body', ['fontSize', 'lineHeight', 'fontFamily', 'backgroundColor', 'color']),
    },
    navButtons: [...document.querySelectorAll('.studio-sidebar button')].map(el => ({ text: (el.innerText || '').trim().slice(0, 40), rect: rect(el), cls: el.className?.toString?.().slice(0, 80) })),
    avatarInline: (() => { const el = document.querySelector('.tuling-avatar'); return el ? { style: el.getAttribute('style') } : null })(),
  }
})
writeFileSync(`${repo}/apps/desktop-egui/out/reference-geometry-chat.json`, JSON.stringify(geometry, null, 2))
console.log('geometry saved')

// ---- 参考截图（设备像素 = 2000×1250）----
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
await page.screenshot({ path: `${repo}/docs/pixel-ref/chat-dark.png`, scale: 'device' })
console.log('screenshot saved: docs/pixel-ref/chat-dark.png')
await browser.close().catch(() => {})
process.exit(0)
