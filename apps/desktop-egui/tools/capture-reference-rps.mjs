// 采集/合成 Electron 原版「石头剪刀布」游戏屏参考截图 + 全量 DOM 几何（Skia 复刻对照用）。
//
// 为什么是「合成」而不是直接截图：
//   开源版仓库的猜拳视频素材不随包发布（`resources/rps-game/` 只有 catalog.json + README，
//   没有 media/*.mp4）；主进程 `rpsMediaPresent` 为 false → 从不构造 `RpsGame`，
//   `rps.status` 返回「没有可用的猜拳视频」。也就是说本机无法让原版真正打开猜拳窗口
//   （`rps.start` 不可达），只能按 ui-spec 合成参考图。
//
// 合成方式（仍是 Chromium 152 同源渲染，不是手绘）：
//   1. 直接引用原版 `apps/desktop/renderer/src` 的全部样式表（main.tsx 的加载顺序）
//      与真实素材（TooDesktopSans.woff2、assets/rps/*.png）；
//   2. 用 `rps-game.tsx` 的真实 DOM 结构与默认开局态（phase=choosing、第 1 局、0:0:0、
//      页脚 `1 / 2 / 3 出拳`）；
//   3. 控件窗按原版 `rpsControlsBounds(workArea=1600×1000, scale=1.25)` 的真实几何
//      252×336 放在 (20, 332)（左外侧五分之一、垂直居中）；视频窗铺满，但没有视频帧，
//      用视频窗自己的底色 `--desktop-loading-bg`（#ffedf4）作为底层；
//   4. 原生 125% 渲染 2000×1250 设备像素并截图。
//
// 两处「合成」细节（报告里如实记录）：
//   - 真实控件窗的视口是 252 CSS 宽，`@media(min-width:360px)` 不命中（用列式布局）。
//     合成页视口是 1600 宽，所以把该 media query 的上界改成 3600px 以保持与真实窗口
//     相同的级联结果（**只改这一处**，其余样式原样）。
//   - 视频层没有视频帧：底层用视频窗自身的 `--desktop-loading-bg` 铺满。
//   另外同时产出 iframe 版（视口 252×336，media query 原样）到 `out/rps-iframe.png`，
//   用于核对两种合成路径的像素差（应当只有合成层二次混合的 ±1）。
//
// 前置：无（自动拉起独立 Electron 实例；不占用原版数据目录）
// 用法：node tools/capture-reference-rps.mjs
// 输出：
//   docs/pixel-ref/rps-dark.png            2000×1250 设备像素（125%，深色，默认开局态）
//   apps/desktop-egui/out/rps-iframe.png   iframe 变体（252×336 视口）对照图
//   apps/desktop-egui/out/rps-dom.json     控件窗全部元素矩形/计算样式/逐字符行盒
import { mkdirSync, writeFileSync, readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { spawn } from 'node:child_process'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const orig = 'C:/Users/26959/文档/部署测试/TooDesktop'
const renderer = `${orig}/apps/desktop/renderer/src`
const work = `${repo}/apps/desktop-egui/out/rps-synth-app`
const port = process.env.TOO_CDP_PORT || '9367'

// main.tsx 的样式加载顺序（@xyflow base.css 在前，redesign.css 最后）
const CSS = [
  `${orig}/node_modules/@xyflow/react/dist/base.css`,
  `${renderer}/themes.css`,
  `${renderer}/style.css`,
  `${renderer}/editor.css`,
  `${renderer}/generation-runtime.css`,
  `${renderer}/generation.css`,
  `${renderer}/studio.css`,
  `${renderer}/experience.css`,
  `${renderer}/desktop.css`,
  `${renderer}/desktop-interaction.css`,
  `${renderer}/media.css`,
  `${renderer}/music-mode.css`,
  `${renderer}/rps-game.css`,
  `${renderer}/redesign.css`,
]
const styles = CSS.map(f => `/* ${f} */\n${readFileSync(f, 'utf8')}`).join('\n')
// 合成页 1600 宽视口 vs 真实控件窗 252 宽视口：只把 `@media(min-width:360px)` 的上界挪走，
// 让列式布局（真实窗口命中的分支）在合成页生效。其余样式原样。
const stylesWide = styles.replace('@media(min-width:360px)', '@media(min-width:3600px)')

// 控件窗真实几何：rpsControlsBounds(area=1600×1000, scale=1.25)
//   margin = min(20, 1600/16, 1000/16) = 20
//   width  = floor(min(252, 320, 1560, 1638.4)) = 252
//   height = floor(min(336, 960, 1638.4)) = 336
//   x = round(20) = 20；y = round((1000-336)/2) = 332
const PANEL = { x: 20, y: 332, w: 252, h: 336 }
// 视频窗底色（无视频帧时的可见底）；两主题同值
const DESKTOP_LOADING_BG = '#ffedf4'

const panelDom = `<div id="root"><section class="rps-controls" aria-label="桌面石头剪刀布">
<header><strong>猜拳</strong><span class="rps-round-number">第 1 局</span><button class="icon-button" aria-label="退出猜拳" title="退出 · Esc"><svg xmlns="http://www.w3.org/2000/svg" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="lucide lucide-x"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg></button></header>
<div class="rps-score" aria-label="你0比图零零0，平局0次"><span>你</span><b>0</b><i>:</i><b>0</b><span>图零零</span></div>
<div class="rps-round" aria-live="polite"><strong>选一个手势</strong><span></span></div>
<div class="rps-actions"><button class="rps-choice" data-move="rock"><img src="assets/rps/rock-v1.png" alt="" draggable="false"/><strong>石头</strong><kbd>1</kbd></button><button class="rps-choice" data-move="scissors"><img src="assets/rps/scissors-v1.png" alt="" draggable="false"/><strong>剪刀</strong><kbd>2</kbd></button><button class="rps-choice" data-move="paper"><img src="assets/rps/paper-v1.png" alt="" draggable="false"/><strong>布</strong><kbd>3</kbd></button></div>
<footer><span>Esc 退出</span><span>1 / 2 / 3 出拳</span></footer>
</section></div>`

// 单遍合成页（最终参考图）：视频窗底色 + 控件窗 DOM（同 252×336 布局）
const singleHtml = `<!doctype html>
<html lang="zh-CN" class="rps-controls-surface" data-theme="dark">
<head><meta charset="UTF-8"/><base href="${pathToFileURL(renderer + '/').href}"/><title>rps-ref</title>
<style>${stylesWide}</style>
<style>
  html,body{margin:0;width:1600px;height:1000px;overflow:hidden;background:${DESKTOP_LOADING_BG}}
  #controls-window{position:absolute;left:${PANEL.x}px;top:${PANEL.y}px;width:${PANEL.w}px;height:${PANEL.h}px}
</style></head>
<body class="rps-controls-surface"><div id="controls-window">${panelDom}</div></body></html>`

// iframe 变体（对照）：252×336 视口 + 原样 media query
const windowHtml = `<!doctype html>
<html lang="zh-CN" class="rps-controls-surface" data-theme="dark">
<head><meta charset="UTF-8"/><base href="${pathToFileURL(renderer + '/').href}"/><title>rps-controls</title>
<style>${styles}</style>
<style>html.rps-controls-surface,body.rps-controls-surface{background:transparent}</style>
</head>
<body class="rps-controls-surface">${panelDom}</body></html>`
const iframeHtml = `<!doctype html>
<html lang="zh-CN" data-theme="dark">
<head><meta charset="UTF-8"/><title>rps-ref-iframe</title>
<style>
  html,body{margin:0;width:1600px;height:1000px;overflow:hidden;background:${DESKTOP_LOADING_BG}}
  #controls-window{position:absolute;left:${PANEL.x}px;top:${PANEL.y}px;width:${PANEL.w}px;height:${PANEL.h}px;border:0;background:transparent;display:block}
</style></head>
<body><iframe id="controls-window" src="rps-window.html"></iframe></body></html>`

mkdirSync(work, { recursive: true })
writeFileSync(`${work}/rps-window.html`, windowHtml)
writeFileSync(`${work}/iframe.html`, iframeHtml)
writeFileSync(`${work}/index.html`, singleHtml)
// 极简 Electron 壳：1600×1000 CSS 的无边框窗口（125% → 2000×1250 设备像素），
// 只加载合成页；截图由 playwright CDP 完成（与其它屏幕的采集通道一致）。
writeFileSync(`${work}/package.json`, JSON.stringify({ name: 'rps-synth', version: '1.0.0', main: 'main.js' }))
writeFileSync(`${work}/main.js`, `const {app, BrowserWindow} = require('electron')
const path = require('node:path')
// 独立 userData：不碰原版实例的 profile（原版实例可能正被其它采集占用）。
app.setPath('userData', path.join(__dirname, 'userdata'))
app.setName('rps-synth')
app.whenReady().then(() => {
  const win = new BrowserWindow({
    width: 1600, height: 1000, useContentSize: true, frame: false, resizable: false,
    backgroundColor: '${DESKTOP_LOADING_BG}', show: true,
    webPreferences: { contextIsolation: true, sandbox: false },
  })
  win.setMenuBarVisibility(false)
  win.setAlwaysOnTop(true, 'screen-saver')
  void win.loadFile(path.join(__dirname, 'index.html'))
})
app.on('window-all-closed', () => app.quit())
`)

const child = spawn(`${orig}/node_modules/electron/dist/electron.exe`, [
  '--no-sandbox',
  '--force-device-scale-factor=1.25',
  `--remote-debugging-port=${port}`,
  // 必须传 **main.js 文件路径**：Electron 44 用「应用目录」形式启动裸 app 会在
  // 浏览器进程初始化时 0xc0000005 崩溃（本机实测 3 次），文件路径形式正常。
  `${work}/main.js`,
], {
  cwd: work,
  env: { ...process.env, ELECTRON_RUN_AS_NODE: undefined },
  stdio: 'ignore',
  windowsHide: false,
})

const sleep = ms => new Promise(r => setTimeout(r, ms))

async function findPage() {
  for (let i = 0; i < 60; i++) {
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
      const pages = browser.contexts().flatMap(c => c.pages())
      const page = pages.find(p => p.url().includes('rps-synth-app/index.html'))
      if (page) return { browser, page }
      await browser.close().catch(() => {})
    } catch { /* 还没起来 */ }
    await sleep(500)
  }
  throw new Error('等不到 rps 合成窗口')
}

const { browser, page } = await findPage()
page.setDefaultTimeout(30000)

const dumpFn = () => {
  const scope = document.querySelector('#controls-window')
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(4), y: +r.y.toFixed(4), w: +r.width.toFixed(4), h: +r.height.toFixed(4), right: +r.right.toFixed(4), bottom: +r.bottom.toFixed(4) } }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'borderTopWidth', 'borderRightWidth', 'borderBottomWidth', 'borderLeftWidth', 'borderTopColor', 'borderRightColor', 'borderBottomColor', 'borderLeftColor', 'borderRadius', 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'marginTop', 'marginRight', 'marginBottom', 'marginLeft', 'gap', 'rowGap', 'columnGap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'fontOpticalSizing', 'fontVariantNumeric', 'fontFeatureSettings', 'opacity', 'transform', 'boxSizing', 'overflow', 'whiteSpace', 'minHeight', 'minWidth', 'height', 'width', 'flexDirection', 'alignItems', 'justifyContent', 'flex', 'textAlign', 'verticalAlign', 'objectFit', 'objectPosition', 'zoom', 'isolation', 'fill', 'stroke', 'strokeWidth', 'strokeLinecap', 'strokeLinejoin', 'wordBreak', 'overflowWrap', 'textOverflow']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 80)
  const chain = el => { const out = []; for (let e = el; e && out.length < 6; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 40)); return out.join(' < ') }

  const els = []
  for (const el of scope.querySelectorAll('*')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'title', 'br'].includes(tag)) continue
    const r = el.getBoundingClientRect()
    if (r.width < 0.2 || r.height < 0.2) continue
    els.push({ tag, cls: cls(el), chain: chain(el), rect: R(el), style: style(el), text: (el.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 120) })
  }

  const texts = []
  const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT)
  for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
    const raw = tn.textContent
    const t = raw.replace(/\s+/g, ' ').trim()
    if (!t) continue
    const p = tn.parentElement
    if (!p || p.closest('svg')) continue
    const r = p.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(p)
    const range = document.createRange(); range.selectNodeContents(tn)
    const lines = [...range.getClientRects()].map(b => ({ x: +b.x.toFixed(4), y: +b.y.toFixed(4), w: +b.width.toFixed(4), h: +b.height.toFixed(4) }))
    const chars = []
    for (let i = 0; i < raw.length; i++) {
      const cr = document.createRange(); cr.setStart(tn, i); cr.setEnd(tn, i + 1)
      const cb = cr.getBoundingClientRect()
      chars.push({ ch: raw[i], x: +cb.x.toFixed(4), w: +cb.width.toFixed(4) })
    }
    texts.push({ raw, text: t, parent: cls(p), chain: chain(p), rect: R(p), lines, chars, fontSize: cs.fontSize, fontWeight: cs.fontWeight, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, color: cs.color, fontFamily: cs.fontFamily, fontVariantNumeric: cs.fontVariantNumeric, fontFeatureSettings: cs.fontFeatureSettings, whiteSpace: cs.whiteSpace, textAlign: cs.textAlign })
  }

  const imgs = []
  for (const i of scope.querySelectorAll('img')) {
    const cs = getComputedStyle(i)
    imgs.push({ chain: chain(i), rect: R(i), naturalW: i.naturalWidth, naturalH: i.naturalHeight, objectFit: cs.objectFit, objectPosition: cs.objectPosition, opacity: cs.opacity, src: i.currentSrc.slice(-40) })
  }

  const svgs = []
  for (const s of scope.querySelectorAll('svg')) {
    const cs = getComputedStyle(s)
    svgs.push({ cls: s.getAttribute('class'), rect: R(s), color: cs.color, strokeWidth: cs.strokeWidth, width: cs.width, height: cs.height, outer: s.outerHTML.slice(0, 500) })
  }

  const root = getComputedStyle(document.documentElement)
  const custom = {}
  for (const p of ['--rps-paper', '--rps-edge', '--rps-ink', '--rps-muted', '--rps-glass', '--rps-glass-edge', '--rps-glass-hover', '--rps-caption-bg', '--rps-caption-ink', '--rps-pink', '--rps-blue', '--rps-cream', '--rps-accent', '--rps-blue-ink', '--desktop-loading-bg', '--radius-control', '--radius-card', '--radius-panel']) custom[p] = root.getPropertyValue(p).trim()

  const panel = scope.querySelector('.rps-controls')
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    theme: document.documentElement.dataset.theme,
    zoom: getComputedStyle(document.documentElement).zoom,
    panelRect: panel ? R(panel) : null,
    media360: matchMedia('(min-width:360px)').matches,
    custom, els, texts, imgs, svgs,
  }
}

async function settle(target) {
  await target.evaluate(() => document.fonts.ready)
  await target.waitForFunction(() => [...document.images].every(i => i.complete && i.naturalWidth > 0), null, { timeout: 20000 })
  await target.evaluate(() => Promise.all([...document.images].map(i => i.decode())))
  await target.evaluate(() => { const s = document.createElement('style'); s.textContent = '*{transition:none!important;animation:none!important}'; document.head.append(s) })
  await target.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))))
}

const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }))
console.log('page viewport:', JSON.stringify(vp))
if (vp.w < 1600 || vp.h < 1000 || Math.abs(vp.dpr - 1.25) > 0.01) throw new Error('视口小于 1600×1000@1.25')
// Electron 44 + frame:false 在 Win11 上 innerWidth 多 2px（窗口边框），
// 合成页固定 1600×1000、overflow:hidden，截图按 clip 只取左上 1600×1000 CSS。
if (vp.w !== 1600 || vp.h !== 1000) console.log(`注意：窗口视口 ${vp.w}×${vp.h}，截图按 clip 1600×1000 截取`)

mkdirSync(`${repo}/apps/desktop-egui/out`, { recursive: true })
mkdirSync(`${repo}/docs/pixel-ref`, { recursive: true })
const shotOpts = path => ({ path, scale: 'device', clip: { x: 0, y: 0, width: 1600, height: 1000 } })

// ---- 单遍合成（最终参考图）----
await page.bringToFront().catch(() => {})
await settle(page)
const dump = await page.evaluate(dumpFn)
writeFileSync(`${repo}/apps/desktop-egui/out/rps-dom.json`, JSON.stringify(dump, null, 1))
console.log('dom:', dump.els.length, 'els,', dump.texts.length, 'texts,', dump.imgs.length, 'imgs,', dump.svgs.length, 'svgs, media360:', dump.media360)
console.log('panel:', JSON.stringify(dump.panelRect))
console.log('custom:', JSON.stringify(dump.custom))
await page.screenshot(shotOpts(`${repo}/docs/pixel-ref/rps-dark.png`))
console.log('screenshot saved: docs/pixel-ref/rps-dark.png')

// 圆角裁剪探针：去掉 `#root{border-radius:18px;overflow:hidden}` 再截一张，
// 用来分辨「面板圆角自身的 AA」与「裁剪掩膜二次相乘」——复刻屏圆角残差的归因证据。
await page.addStyleTag({ content: '#root{border-radius:0!important;overflow:visible!important}' })
await settle(page)
await page.screenshot(shotOpts(`${repo}/apps/desktop-egui/out/rps-noclip.png`))
console.log('screenshot saved: out/rps-noclip.png')

// ---- iframe 变体（对照：真实 252×336 视口 + 原样 media query）----
await page.goto(pathToFileURL(`${work}/iframe.html`).href)
let frame = null
for (let i = 0; i < 40 && !frame; i++) {
  frame = page.frames().find(f => f.url().includes('rps-window.html')) || null
  if (!frame) await sleep(250)
}
if (!frame) throw new Error('找不到控件窗 iframe')
await frame.waitForSelector('.rps-controls')
const winVp = await frame.evaluate(() => ({ w: innerWidth, h: innerHeight }))
console.log('controls iframe viewport:', JSON.stringify(winVp))
await settle(frame)
await page.screenshot(shotOpts(`${repo}/apps/desktop-egui/out/rps-iframe.png`))
console.log('screenshot saved: out/rps-iframe.png')

if (!dump.custom['--rps-glass'].startsWith('rgba(40, 35, 43')) console.warn('警告：--rps-glass 不是深色值', dump.custom['--rps-glass'])

await browser.close().catch(() => {})
child.kill()
await sleep(300)
process.exit(0)
