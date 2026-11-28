// 采集 Electron 原版「桌面悬浮球」参考：球本体（透明窗）+ 展开面板（聊聊 tab，默认态）。
//
// 采集条件：正常运行时悬浮球/面板是「桌面宿主」子进程里的窗口（无调试端口），且桌面装扮
// 需要 Lively 壁纸引擎才能 apply；本机无 Explorer 桌面子窗口（SetParent 返回 5），
// 原版 interaction-check 会因此在挂载断言处失败并销毁窗口。
//
// 办法：用 `--desktop-check` + TOO_WARDROBE_CHECK_SCOPE=interaction 启动（壁纸后端被打桩、
// 桌面窗口留在主进程，CDP 可见），在主进程 Node inspector 上：
//   1. 把 runInteractionCheck 入口打断点，暂存 core/launcher；
//   2. 把 launcher.dispose/report 与 core.desktop.stop 打桩（只影响采集实例），让窗口活下来；
//   3. 把 app.exit/app.quit 打桩，恢复执行；检查失败后实例仍存活；
//   4. 用暂存的 launcher 打开面板、把窗口 resize 到真实尺寸并显示；
//   5. CDP 截图 + 全量 DOM。
//
// 前置：TOO_DATA_DIR 指向已准备的数据目录（settings.setupDone=true，且 shirt-v1 至少有一张
// 日常壁纸）；见 tools/prepare-floating-ball-outfit.mjs。
// 用法：node tools/capture-reference-floating-ball.mjs
// 输出：
//   out/floating-ball-orb.png        悬浮球窗口整页（400×548 CSS，透明）
//   out/floating-ball-panel.png      面板窗口整页（400×480 CSS）
//   out/floating-ball-dom.json       两个窗口的元素矩形/样式/文本行盒/SVG/图片
import { spawn } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const repo = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust'
const appRepo = 'C:/Users/26959/文档/部署测试/TooDesktop'
const dataDir = `${repo}/apps/desktop-egui/out/floating-ball-ref-data`
const electron = `${appRepo}/node_modules/electron/dist/electron.exe`
const pagePort = process.env.TOO_CDP_PORT || '9362'
const nodePort = process.env.TOO_NODE_PORT || '9370'
const sleep = ms => new Promise(r => setTimeout(r, ms))

// ---- 1. 启动独立实例 ----
const child = spawn(electron, ['--no-sandbox', '--force-device-scale-factor=1.25', `--remote-debugging-port=${pagePort}`, `--inspect=${nodePort}`, '--desktop-check', appRepo], {
  env: { ...process.env, TOO_DATA_DIR: dataDir, TOO_WARDROBE_CHECK_SCOPE: 'interaction', ELECTRON_RUN_AS_NODE: undefined },
  stdio: ['ignore', 'pipe', 'pipe'],
  windowsHide: true,
})
const appLog = []
child.stdout.on('data', d => appLog.push(String(d)))
child.stderr.on('data', d => appLog.push(String(d)))
let killed = false
const kill = () => { if (!killed) { killed = true; try { child.kill() } catch {} } }
process.on('exit', kill)

async function waitJson(url, tries = 300) {
  for (let i = 0; i < tries; i++) {
    try { const r = await fetch(url); if (r.ok) return await r.json() } catch {}
    await sleep(100)
  }
  throw new Error('等待失败: ' + url)
}

// ---- 2. Node inspector：断点暂存 launcher，打桩退出/销毁 ----
const nodeTarget = (await waitJson(`http://127.0.0.1:${nodePort}/json/list`))[0]
const ws = new WebSocket(nodeTarget.webSocketDebuggerUrl)
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject })
let nextId = 1
const pending = new Map()
const events = []
ws.onmessage = event => {
  const msg = JSON.parse(event.data)
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id) }
  else if (msg.method) events.push(msg)
}
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = nextId++
    pending.set(id, msg => {
      if (msg.error) reject(new Error(method + ': ' + JSON.stringify(msg.error)))
      else resolve(msg.result)
    })
    ws.send(JSON.stringify({ id, method, params }))
  })
}
async function evaluate(expression, awaitPromise = true) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true })
  if (r.exceptionDetails) throw new Error('eval: ' + JSON.stringify(r.exceptionDetails).slice(0, 900))
  return r.result?.value
}

await send('Runtime.enable')
await send('Debugger.enable')
// 只在采集实例的 main bundle 上按行号断点：out/main/index.js 的 runInteractionCheck 入口 try {。
// 该文件由原版构建产物直接运行（未做任何修改）；行号取自堆栈（1-based 8152 → 0-based 8151）。
const bp = await send('Debugger.setBreakpointByUrl', {
  lineNumber: 8151,
  urlRegex: 'TooDesktop/out/main/index\\.js$',
})
console.log('breakpoint:', JSON.stringify(bp))
// app.exit/quit 打桩（无论检查何时失败，实例都不退出）
const early = await evaluate(`(async()=>{
  let e; try { e = await import('electron') } catch {}
  if (!e) try { e = process.mainModule.require('electron') } catch {}
  if (!e) return { error: 'electron module unavailable' }
  globalThis.__tooElectron = e
  e.app.exit = () => {}
  e.app.quit = () => {}
  return { ok: true }
})()`)
console.log('early patch:', JSON.stringify(early))
if (early?.error) { kill(); throw new Error(early.error) }

// 等断点命中
let paused
for (let i = 0; i < 300 && !paused; i++) {
  paused = events.find(e => e.method === 'Debugger.paused')
  if (!paused) await sleep(100)
}
if (!paused) {
  console.error('断点未命中；日志：\n' + appLog.join('').slice(-4000))
  kill()
  throw new Error('breakpoint not hit')
}
console.log('paused at:', paused.params.callFrames[0]?.location)
const frameId = paused.params.callFrames[0].callFrameId
const stash = await send('Debugger.evaluateOnCallFrame', {
  callFrameId: frameId,
  expression: `(()=>{
    globalThis.__launcher = launcher2
    globalThis.__core = core2
    launcher2.dispose = () => {}
    launcher2.report = () => {}
    core2.desktop.stop = async () => {}
    return { hasLauncher: !!launcher2, allowed: launcher2.allowed }
  })()`,
  returnByValue: true,
})
console.log('stash:', JSON.stringify(stash.result?.value), stash.exceptionDetails ? JSON.stringify(stash.exceptionDetails).slice(0, 400) : '')
await send('Debugger.resume')

// ---- 3. 页面（orb 在检查 apply 后创建）----
await waitJson(`http://127.0.0.1:${pagePort}/json/version`, 300)
const browser = await chromium.connectOverCDP(`http://127.0.0.1:${pagePort}`)
const context = browser.contexts()[0]
async function findPage(pred, tries = 300) {
  for (let i = 0; i < tries; i++) {
    for (const p of await context.pages()) if (await pred(p).catch(() => false)) return p
    await sleep(120)
  }
  return undefined
}
const isOrb = p => p.evaluate(() => !!document.querySelector('.interaction-orb')).catch(() => false)
const isPanel = p => p.evaluate(() => !!document.querySelector('.companion-popover')).catch(() => false)
const orbPage = await findPage(isOrb, 400)
if (!orbPage) {
  console.error('找不到悬浮球页面；日志：\n' + appLog.join('').slice(-5000))
  kill()
  throw new Error('orb page missing')
}
console.log('orb page:', await orbPage.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio })))

// 等检查失败并走完 finally（dispose/stop 已打桩）；再自己驱动 launcher 打开面板
await sleep(2500)
const open = await evaluate(`(async()=>{
  const l = globalThis.__launcher
  if (!l) return { error: 'no launcher' }
  try { await l.action({ type: 'panel', open: true, tab: 'chat' }) } catch (e) { return { error: String(e), allowed: l.allowed, disposed: l.disposed } }
  return { ok: true, allowed: l.allowed, disposed: l.disposed, loaded: l.loaded, state: l.state?.outfitId }
})()`)
console.log('open panel:', JSON.stringify(open))
if (open?.error) { console.error(appLog.join('').slice(-3000)); kill(); throw new Error(open.error) }
const panelPage = await findPage(isPanel, 300)
if (!panelPage) { console.error(appLog.join('').slice(-3000)); kill(); throw new Error('panel page missing') }
console.log('panel page:', await panelPage.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio, popover: document.querySelector('.companion-popover')?.getBoundingClientRect().toJSON() })))

// 主进程：resize 到真实尺寸（400×548 悬浮球窗口 / 400×480 面板窗口）并显示；再 publish 一次布局
const arranged = await evaluate(`(async()=>{
  const { BrowserWindow } = globalThis.__tooElectron
  const l = globalThis.__launcher
  const out = []
  for (const w of BrowserWindow.getAllWindows()) {
    const info = await w.webContents.executeJavaScript("({orb:!!document.querySelector('.interaction-orb'),popover:!!document.querySelector('.companion-popover'),w:innerWidth,h:innerHeight})")
    out.push({ id: w.id, before: w.getBounds(), info })
    if (info.orb) { w.setBounds({ x: 80, y: 80, width: 400, height: 548 }); w.showInactive() }
    if (info.popover) { w.setBounds({ x: 80, y: 660, width: 400, height: 480 }); w.showInactive() }
  }
  try { l.publish() } catch (e) { out.push({ publishError: String(e) }) }
  return out
})()`)
console.log('arrange:', JSON.stringify(arranged))
await sleep(900)
// 再次 publish，确保面板窗口拿到 menu 布局（launcher.publish 对 panel 窗口发 menu{x:0,y:0}）
const republish = await evaluate(`(()=>{ try { globalThis.__launcher.publish(); return { ok: true } } catch (e) { return { error: String(e) } } })()`)
console.log('republish:', JSON.stringify(republish))
await sleep(500)

// 深色主题 + 字体/图片稳定
async function preparePage(p, label) {
  await p.evaluate(() => { document.documentElement.dataset.theme = 'dark' })
  await p.evaluate(() => document.fonts.ready)
  await p.evaluate(() => Promise.all([...document.images].map(i => i.complete ? null : new Promise(r => { i.onload = r; i.onerror = r }))))
  await sleep(400)
  const info = await p.evaluate(() => ({
    label: document.querySelector('.companion-popover') ? 'panel' : 'orb',
    w: innerWidth, h: innerHeight, dpr: devicePixelRatio,
    theme: document.documentElement.dataset.theme,
    bodyBg: getComputedStyle(document.body).backgroundColor,
    orbBg: document.querySelector('.interaction-orb') ? getComputedStyle(document.querySelector('.interaction-orb')).backgroundColor : null,
    popover: document.querySelector('.companion-popover')?.getBoundingClientRect().toJSON() ?? null,
    orb: document.querySelector('.interaction-orb')?.getBoundingClientRect().toJSON() ?? null,
    font: getComputedStyle(document.body).fontFamily,
  }))
  console.log(label, JSON.stringify(info))
  return info
}
await preparePage(orbPage, 'orb')
await preparePage(panelPage, 'panel')

// ---- 4. 截图 ----
mkdirSync(`${repo}/apps/desktop-egui/out`, { recursive: true })
await panelPage.screenshot({ path: `${repo}/apps/desktop-egui/out/floating-ball-panel.png`, omitBackground: true, scale: 'device' })
await orbPage.screenshot({ path: `${repo}/apps/desktop-egui/out/floating-ball-orb.png`, omitBackground: true, scale: 'device' })
console.log('screenshots saved')

// ---- 5. 全量 DOM ----
const dumpPage = async p => p.evaluate(() => {
  const R = el => { const r = el.getBoundingClientRect(); return { x: +r.x.toFixed(3), y: +r.y.toFixed(3), w: +r.width.toFixed(3), h: +r.height.toFixed(3), right: +r.right.toFixed(3), bottom: +r.bottom.toFixed(3) } }
  const cls = el => (el.className?.toString?.() || el.tagName).slice(0, 100)
  const pa = el => { const out = []; for (let e = el; e && out.length < 5; e = e.parentElement) out.push((e.className?.toString?.() || e.tagName).slice(0, 50)); return out.join(' < ') }
  const STYLE_PROPS = ['display', 'position', 'backgroundColor', 'backgroundImage', 'borderTopWidth', 'borderTopColor', 'borderRightWidth', 'borderRightColor', 'borderBottomWidth', 'borderBottomColor', 'borderLeftWidth', 'borderLeftColor', 'borderRadius', 'padding', 'margin', 'gap', 'color', 'fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'fontFamily', 'opacity', 'transform', 'boxShadow', 'outline', 'outlineOffset', 'overflow', 'textAlign', 'whiteSpace', 'minHeight', 'minWidth', 'height', 'width', 'alignItems', 'justifyContent', 'flexDirection', 'gridTemplateColumns', 'aspectRatio', 'objectFit', 'strokeWidth', 'stroke', 'textOverflow']
  const style = el => { const cs = getComputedStyle(el); return Object.fromEntries(STYLE_PROPS.map(p => [p, cs[p]])) }
  const scope = document.querySelector('.interaction-widget') || document.body
  const els = []
  for (const el of scope.querySelectorAll('*')) {
    const tag = el.tagName.toLowerCase()
    if (['path', 'circle', 'rect', 'line', 'g', 'defs', 'title', 'br', 'stop', 'lineargradient'].includes(tag)) continue
    const r = el.getBoundingClientRect()
    if (r.width < 0.4 || r.height < 0.4) continue
    els.push({ tag, cls: cls(el), chain: pa(el), rect: R(el), style: style(el), text: (el.innerText || '').trim().slice(0, 300) })
  }
  const texts = []
  const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT)
  for (let tn = walker.nextNode(); tn; tn = walker.nextNode()) {
    const t = tn.textContent.replace(/\s+/g, ' ').trim()
    if (!t) continue
    const parent = tn.parentElement
    if (!parent || parent.closest('svg')) continue
    const r = parent.getBoundingClientRect()
    if (!r.width || !r.height) continue
    const cs = getComputedStyle(parent)
    const range = document.createRange(); range.selectNodeContents(tn)
    const lines = [...range.getClientRects()].map(b => ({ x: +b.x.toFixed(3), y: +b.y.toFixed(3), w: +b.width.toFixed(3), h: +b.height.toFixed(3) }))
    texts.push({ text: t.slice(0, 200), parent: cls(parent), chain: pa(parent), rect: R(parent), lines, fontSize: cs.fontSize, fontWeight: cs.fontWeight, color: cs.color, lineHeight: cs.lineHeight, letterSpacing: cs.letterSpacing, textAlign: cs.textAlign, fontFamily: cs.fontFamily })
  }
  const svgs = [...scope.querySelectorAll('svg')].map(s => ({ cls: s.getAttribute('class'), chain: pa(s), rect: R(s), color: getComputedStyle(s).color, outer: s.outerHTML.slice(0, 1400) }))
  const imgs = [...scope.querySelectorAll('img')].map(i => ({ chain: pa(i), rect: R(i), src: i.currentSrc.slice(-160), natural: [i.naturalWidth, i.naturalHeight], style: style(i) }))
  const custom = {}
  const rs = getComputedStyle(document.documentElement)
  for (const p of ['--canvas', '--panel', '--field', '--hover', '--text', '--text-secondary', '--text-muted', '--text-faint', '--line', '--line-strong', '--accent-line', '--accent-wash', '--accent-text', '--accent-ink', '--pink', '--blue', '--primary-bg', '--primary-text', '--shell', '--focus', '--radius-card', '--radius-control']) custom[p] = rs.getPropertyValue(p).trim()
  const widget = document.querySelector('.interaction-widget')
  return {
    viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
    theme: document.documentElement.dataset.theme,
    bodyClass: document.body.className,
    htmlClass: document.documentElement.className,
    widget: widget ? R(widget) : null,
    orb: document.querySelector('.interaction-orb') ? R(document.querySelector('.interaction-orb')) : null,
    orbCoreImg: document.querySelector('.orb-core img') ? R(document.querySelector('.orb-core img')) : null,
    popover: document.querySelector('.companion-popover') ? R(document.querySelector('.companion-popover')) : null,
    custom, els, texts, svgs, imgs,
  }
})
const dom = { orb: await dumpPage(orbPage), panel: await dumpPage(panelPage) }
writeFileSync(`${repo}/apps/desktop-egui/out/floating-ball-dom.json`, JSON.stringify(dom, null, 1))
console.log('dom saved: orb els', dom.orb.els.length, 'texts', dom.orb.texts.length, '/ panel els', dom.panel.els.length, 'texts', dom.panel.texts.length)
console.log('panel rect:', JSON.stringify(dom.panel.popover), 'orb rect:', JSON.stringify(dom.orb.orb), 'orb img:', JSON.stringify(dom.orb.orbCoreImg))
console.log('panel texts:', dom.panel.texts.map(t => t.text).join(' | '))
console.log('orb texts:', dom.orb.texts.map(t => t.text).join(' | '))

await browser.close().catch(() => {})
kill()
await sleep(600)
process.exit(0)
