import { BrowserWindow, screen } from 'electron'
import { join } from 'node:path'
import { writeFileSync, readFileSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'
import type { DesktopLayout, EventDraft, PublishedEvent, Reply, Snapshot } from '../../../packages/contracts/index.ts'
import { createAction } from '../../../packages/events/animation.ts'
import type { OverlayFactory } from '../../../packages/events/coordinator.ts'
import { NativeClient } from '../../../packages/integrations/native.ts'
const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
export async function runSmoke(main: BrowserWindow, core: Application, dataDir: string, overlays: OverlayFactory, nativePath: string) {
  main.showInactive()
  async function call(command: unknown) { const reply = await main.webContents.executeJavaScript(`window.too.request(${JSON.stringify(command)})`) as Reply; assert.equal(reply.ok, true, JSON.stringify(reply)); return reply.ok ? reply.data : undefined }
  async function click(text: string) { await main.webContents.executeJavaScript(`(() => {const name=${JSON.stringify(text)};const button=[...document.querySelectorAll('button')].find(b=>b.getAttribute('aria-label')===name||b.textContent.trim()===name||b.querySelector('strong')?.textContent===name);if(!button)throw new Error('Missing button: '+name);if(button.disabled)throw new Error('Disabled button: '+name);button.click()})()`); await delay(200) }
  const results: string[] = []
  const initialDrafts = core.store.drafts().length, initialPublished = core.store.published().length
  assert.equal(initialPublished, 1)
  assert.equal(core.store.assets().length, 4); assert.equal(core.health[0].status, 'ready'); results.push('real image/video decoding and native handshake')
  writeFileSync(join(dataDir, 'smoke-ui.png'), (await main.webContents.capturePage()).toPNG())
  await click('演出编辑')
  assert.equal(core.store.drafts().length, initialDrafts)
  await click('新建演出')
  await click('创建演出')
  await click('桌面')
  await click('隐藏图标')
  await click('保存草稿')
  let snapshot = await call({ type: 'snapshot' }) as Snapshot
  assert.equal(snapshot.drafts.length, initialDrafts + 1); assert.equal(snapshot.drafts[0].spec.actions.length, 2)
  await click('发布演出')
  snapshot = await call({ type: 'snapshot' }) as Snapshot
  assert.equal(snapshot.published.length, initialPublished + 1)
  const published = snapshot.published[0]
  await call({ type: 'draft.save', spec: { ...published.spec, name: '修改后的草稿', actions: [] } })
  assert.equal(core.store.revision(published.revisionId).spec.actions.length, 2)
  await delay(250)
  writeFileSync(join(dataDir, 'smoke-editor.png'), (await main.webContents.capturePage()).toPNG())
  results.push('editor UI: choose video, add action, save, publish; published revision remains immutable')
  const config = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'))
  const headers = { 'Content-Type': 'application/json', Authorization: `Bearer ${config.token}` }
  const message = { v: 1, requestId: randomUUID(), command: { type: 'snapshot' } }
  assert.equal((await fetch(config.endpoint, { method: 'POST', body: JSON.stringify(message) })).status, 401)
  assert.equal((await fetch(config.endpoint, { method: 'POST', headers: { ...headers, Origin: 'https://example.invalid' }, body: JSON.stringify(message) })).status, 401)
  assert.equal((await fetch(config.endpoint, { method: 'POST', headers, body: JSON.stringify(message) })).status, 200)
  assert.equal((await fetch(config.endpoint, { method: 'POST', headers, body: JSON.stringify(message) })).status, 409)
  for (const command of [{ type: 'event.package.import' }, { type: 'event.package.cancel' }, { type: 'event.package.export', source: 'published', id: published.revisionId }]) assert.equal((await fetch(config.endpoint, { method: 'POST', headers, body: JSON.stringify({ ...message, requestId: randomUUID(), command }) })).status, 403)
  results.push('loopback API: authentication, browser-origin rejection, duplicate request rejection')
  // Same production coordinator; smoke never blocks input. Later icon checks
  // temporarily change visibility and verify recovery, without moving files.
  const spec: EventDraft = { ...published.spec, id: randomUUID(), name: '自动播放验证', actions: [], durationMs: 2500 }
  const rehearsal = await call({ type: 'event.publish', spec }) as PublishedEvent
  const beforeWindows = BrowserWindow.getAllWindows().length, aborted = new AbortController()
  const preparation = overlays.prepare(spec, core.store.asset(spec.assetId!), { progress() {}, ended() {}, error() {} }, aborted.signal)
  aborted.abort()
  await assert.rejects(preparation, { name: 'AbortError' })
  assert.equal(BrowserWindow.getAllWindows().length, beforeWindows)
  results.push('cancelling real overlay preparation destroys the hidden window immediately')
  const existingWindows = new Set(BrowserWindow.getAllWindows().map(window => window.id))
  const closedPreparation = overlays.prepare(spec, core.store.asset(spec.assetId!), { progress() {}, ended() {}, error() {} }, new AbortController().signal)
  const preparingWindow = BrowserWindow.getAllWindows().find(window => !existingWindows.has(window.id))
  assert.ok(preparingWindow); preparingWindow.destroy()
  await assert.rejects(closedPreparation, /播放窗口已关闭/)
  results.push('unexpected window close during preparation rejects the request without leaving it pending')
  const observer = new NativeClient(nativePath); observer.on('fault', () => {}); await observer.open()
  const display = screen.getPrimaryDisplay(), beforeEvent = new Set(BrowserWindow.getAllWindows().map(window => window.id))
  await call({ type: 'event.trigger', revisionId: rehearsal.revisionId })
  assert.equal(core.events.state.phase, 'running')
  const surface = BrowserWindow.getAllWindows().find(window => !beforeEvent.has(window.id)); assert.ok(surface)
  const layer = await observer.request('inspect-window', { hwnd: Number(surface.getNativeWindowHandle().readBigUInt64LE()) }) as { parent: number; parentClass: string; rootClass: string; topmost: boolean; child: boolean; visible: boolean; rect: number[] }
  assert.equal(layer.parentClass, 'WorkerW'); assert.equal(layer.rootClass, 'WorkerW'); assert.equal(layer.topmost, false); assert.equal(layer.child, true); assert.equal(layer.visible, true)
  assert.equal(layer.rect[0], Math.round(display.bounds.x * display.scaleFactor))
  assert.equal(layer.rect[1], Math.round(display.bounds.y * display.scaleFactor))
  assert.equal(layer.rect[2] - layer.rect[0], Math.round(display.bounds.width * display.scaleFactor))
  assert.equal(layer.rect[3] - layer.rect[1], Math.round(display.bounds.height * display.scaleFactor))
  assert.equal(surface.isAlwaysOnTop(), false)
  await delay(300)
  assert.ok(await surface.webContents.executeJavaScript('document.querySelector("video").currentTime > 0'), 'Desktop-layer video clock did not advance')
  writeFileSync(join(dataDir, 'event-desktop-layer.json'), JSON.stringify(layer, null, 2))
  writeFileSync(join(dataDir, 'event-desktop-layer.png'), (await surface.webContents.capturePage()).toPNG())
  results.push('actual event window is a non-topmost WorkerW child beneath desktop icons and apps; physical screen bounds and advancing video verified')
  const second = await main.webContents.executeJavaScript(`window.too.request(${JSON.stringify({ type: 'event.trigger', revisionId: rehearsal.revisionId })})`) as Reply
  assert.equal(second.ok, false); if (!second.ok) assert.equal(second.code, 'busy')
  const deadline = Date.now() + 7000
  while (core.events.busy && Date.now() < deadline) await delay(100)
  assert.equal(core.events.state.phase, 'idle', JSON.stringify(core.events.state)); assert.equal(core.events.state.outcome, 'completed')
  assert.equal(surface.isDestroyed(), true)
  const survivingHost = await observer.request('inspect-window', { hwnd: layer.parent }) as { rootClass: string; visible: boolean }
  assert.equal(survivingHost.rootClass, 'WorkerW'); assert.equal(survivingHost.visible, true); observer.close()
  results.push('ending the event destroys only its media window and preserves the existing desktop wallpaper host')
  await call({ type: 'event.trigger', revisionId: rehearsal.revisionId })
  await call({ type: 'event.cancel' })
  assert.equal(core.events.state.phase, 'idle'); assert.equal(core.events.state.outcome, 'cancelled')
  results.push('real event video + native coordinator: completion, cancellation, concurrent-trigger rejection; input blocking disabled')
  // Real Shell snapshot -> editor parameters -> virtual desktop compositor -> native restore.
  const layout = await call({ type: 'desktop.layout' }) as DesktopLayout
  assert.ok(layout.bounds.width > 0); assert.ok(layout.icons.every(icon => icon.image.startsWith('data:image/png;base64,')))
  await click('显示图标')
  await click('图标')
  await click('添加图标掉落')
  await main.webContents.executeJavaScript("document.querySelector('.timing-settings summary').click()"); await delay(150)
  await main.webContents.executeJavaScript(`(() => { const select=document.querySelector('[aria-label="运动质感"]'); if (!select) throw new Error('Missing select: 运动质感'); select.value='tumble'; select.dispatchEvent(new Event('change',{bubbles:true})); })()`)
  await click('保存草稿')
  assert.ok(core.store.drafts().some(draft => draft.spec.actions.some(action => action.kind === 'icons-fall' && action.style === 'tumble')))
  await main.webContents.executeJavaScript(`(() => { const range=document.querySelector('[aria-label="播放头位置"]'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(range,'0.45'); range.dispatchEvent(new Event('input',{bubbles:true})); range.dispatchEvent(new Event('change',{bubbles:true})); })()`)
  await delay(200)
  writeFileSync(join(dataDir, 'editor-animation.png'), (await main.webContents.capturePage()).toPNG())
  const fall = { ...createAction('icons-fall', 100), durationMs: 3000, staggerMs: 50, style: 'tumble' as const } as ReturnType<typeof createAction>
  const animationSpec: EventDraft = { ...spec, id: randomUUID(), name: '真实图标合成验证', durationMs: 5500, actions: [fall, createAction('show-icons', 4600)] }
  const animation = await call({ type: 'event.publish', spec: animationSpec }) as PublishedEvent
  const watcher = new NativeClient(nativePath); watcher.on('fault', () => {}); await watcher.open()
  try {
    const before = await watcher.request('probe') as { iconsVisible: boolean }
    const existing = new Set(BrowserWindow.getAllWindows().map(w => w.id))
    await call({ type: 'event.trigger', revisionId: animation.revisionId })
    const surface = BrowserWindow.getAllWindows().find(w => !existing.has(w.id)); assert.ok(surface)
    const actual = await watcher.request('inspect-window', { hwnd: Number(surface.getNativeWindowHandle().readBigUInt64LE()) }) as { rect: number[]; topmost: boolean; parentClass: string }
    assert.equal(actual.parentClass, 'WorkerW'); assert.equal(actual.topmost, false)
    assert.deepEqual(actual.rect, [layout.bounds.x, layout.bounds.y, layout.bounds.x + layout.bounds.width, layout.bounds.y + layout.bounds.height])
    const movementDeadline = Date.now() + 1600
    while ((core.events.state.currentMs || 0) < 350 && core.events.busy && Date.now() < movementDeadline) await delay(40)
    writeFileSync(join(dataDir, "animation-clock.json"), JSON.stringify(core.events.state))
    assert.equal((await watcher.request('probe') as { iconsVisible: boolean }).iconsVisible, false)
    const sprites = await surface.webContents.executeJavaScript(`(() => {const layer=document.querySelector('.icon-compositor');return {width:layer.clientWidth,height:layer.clientHeight,visible:[...layer.querySelectorAll('.desktop-icon-sprite')].filter(e=>getComputedStyle(e).visibility==='visible'&&Number(getComputedStyle(e).opacity)>0).length,images:[...layer.querySelectorAll('img')].every(e=>e.complete&&e.naturalWidth>0),clock:document.querySelector('video').currentTime,frame:Number(layer.dataset.frameMs),transforms:[...layer.querySelectorAll('.desktop-icon-sprite')].map(e=>e.style.transform)}})()`)
    assert.equal(sprites.width, layout.bounds.width); assert.equal(sprites.images, true)
    assert.ok(Math.abs(sprites.frame - sprites.clock * 1000) < 150, `Stale animation frame: ${JSON.stringify(sprites)}`)
    if (layout.icons.length && before.iconsVisible) assert.ok(sprites.transforms.some((t: string) => t !== 'translate3d(0.00px,0.00px,0) rotate(0.00deg) scale(1.0000)'))
    if (layout.icons.length && before.iconsVisible) assert.ok(sprites.visible > 0)
    writeFileSync(join(dataDir, 'sprite-diagnostics.json'), JSON.stringify({ sprites, layout: { ...layout, icons: layout.icons.map(({ image, ...icon }) => icon) }, dom: await surface.webContents.executeJavaScript(`(()=>{const e=document.querySelector('.icon-sprite-stage');return {visibility:document.visibilityState,stage:e.getBoundingClientRect().toJSON(),transform:e.style.transform,rects:[...document.querySelectorAll('.desktop-icon-sprite')].map(e=>e.getBoundingClientRect().toJSON())}})()`) }, null, 2))
    // An occluded native child can return its previous surface on first capture.
    // Request a fresh paint and sample again, keeping media time running so the
    // real watchdog deadline is never extended by screenshot/PNG encoding work.
    const firstPaint = await surface.webContents.capturePage()
    writeFileSync(join(dataDir, 'first-icon-paint.png'), firstPaint.toPNG())
    surface.webContents.invalidate()
    await delay(160)
    const painted = await surface.webContents.capturePage()
    writeFileSync(join(dataDir, 'actual-icon-animation.png'), painted.toPNG())
    const bitmap = painted.toBitmap(); let bright = 0
    for (let i = 0; i < bitmap.length; i += 4) if (bitmap[i+3] > 200 && Math.max(bitmap[i],bitmap[i+1],bitmap[i+2]) > 200) bright++
    // The sample video is dark green; bright pixels prove the sprites were painted.
    if (layout.icons.length && before.iconsVisible) assert.ok(bright > 100, `Shell sprites were not painted: ${bright}`)
    const pixels = { ...sprites, presentedBrightPixels: bright }
    const deadline = Date.now() + 5000
    while (core.events.busy && Date.now() < deadline) await delay(80)
    assert.equal(core.events.state.phase, 'idle', JSON.stringify(core.events.state)); assert.equal(core.events.state.outcome, 'completed')
    assert.equal((await watcher.request('probe') as { iconsVisible: boolean }).iconsVisible, before.iconsVisible)
    writeFileSync(join(dataDir, 'icon-animation-result.json'), JSON.stringify({ icons: layout.icons.length, layer: actual, pixels, restored: true }, null, 2))
    results.push('real Shell images and positions, multi-track editor parameters saved, virtual-screen WorkerW animation with nontransparent icon pixels, original icon visibility restored')
  } finally { watcher.close(); await core.events.cancel() }
  writeFileSync(join(dataDir, 'smoke-result.json'), JSON.stringify({ at: new Date().toISOString(), results, title: await main.webContents.executeJavaScript('document.title'), text: await main.webContents.executeJavaScript('document.body.innerText'), snapshot: core.snapshot(), versions: process.versions }, null, 2))
}
