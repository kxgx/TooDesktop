import { BrowserWindow, screen } from 'electron'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { join } from 'node:path'
import { writeFileSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import type { Application } from '../../../packages/core/application.ts'
import type { DesktopLayout, EventDraft, FallAction } from '../../../packages/contracts/index.ts'
import { createAction, motionPresets } from '../../../packages/events/animation.ts'
import { NativeClient } from '../../../packages/integrations/native.ts'

// Development-only real desktop inspection, with input blocking disabled by host.
export async function runVisualCheck(core: Application, directory: string) {
  const asset = core.store.assets().find(a => a.kind === 'video' && (a.durationMs || 0) >= 5500)!
  const spec: EventDraft = { id: randomUUID(), name: '桌面爆炸落地图标诊断', assetId: asset.id, durationMs: 5500, fit: 'cover', muted: true, actions: [createAction('show-desktop', 0), createAction('show-icons', 0), { ...createAction('icons-fall', 500) as FallAction, durationMs: 2500, staggerMs: 0, order: 'center-out', style: 'tumble', settleAtBottom: true, motion: structuredClone(motionPresets.explode.motion) }] }
  const revision = core.store.publish(spec), display = screen.getPrimaryDisplay(), states = []
  const root = join(directory, '../..'), python = join(process.env.USERPROFILE!, '.cache/codex-runtimes/codex-primary-runtime/dependencies/python/python.exe')
  const beforeWindows = new Set(BrowserWindow.getAllWindows().map(w => w.id))
  const observer = new NativeClient(join(root, 'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe')); observer.on('fault', () => {}); await observer.open()
  try {
    const desktop = await observer.request('desktop-layout') as DesktopLayout
    await core.events.trigger(revision, asset)
    const surface = BrowserWindow.getAllWindows().find(w => !beforeWindows.has(w.id))!
    for (const time of [200, 800, 2300, 4300]) {
      const deadline = Date.now() + 3000
      while (core.events.busy && (core.events.state.currentMs || 0) < time && Date.now() < deadline) await new Promise(r => setTimeout(r, 30))
      const layer = await observer.request('inspect-window', { hwnd: Number(surface.getNativeWindowHandle().readBigUInt64LE()) })
      await promisify(execFile)(python, ['-c', 'from PIL import ImageGrab; import sys; ImageGrab.grab(bbox=(0,0,2560,1440),all_screens=True).save(sys.argv[1])', join(directory, `desktop-${time}.png`)], { windowsHide: true, timeout: 5000 })
      states.push({ requestedMs: time, state: structuredClone(core.events.state), layer })
    }
    const sprites = await surface.webContents.executeJavaScript(`([...document.querySelectorAll('.desktop-icon-sprite')].map(node=>{const matrix=new DOMMatrix(node.style.transform);return {id:node.dataset.icon,top:parseFloat(node.style.top)+matrix.m42,opacity:Number(node.style.opacity)}}))`) as { id: string; top: number; opacity: number }[]
    assert.equal(sprites.filter(sprite => sprite.opacity > .99).length, desktop.icons.length)
    const floors = desktop.displays.map(display => display.workArea.y + display.workArea.height - desktop.bounds.y)
    states.push({ compositor: await surface.webContents.executeJavaScript(`({...document.querySelector('.icon-compositor').dataset})`), spriteSample: sprites.slice(0, 12), sourceSample: desktop.icons.slice(0, 12).map(icon => ({ id: icon.id, top: icon.y, height: icon.height })), floors })
    assert.ok(desktop.icons.some(icon => { const sprite = sprites.find(item => item.id === icon.id); return sprite && floors.some(floor => Math.abs(sprite.top + icon.height - floor) < 1) }), 'No icon reached a display work-area floor')
    states.push({ landing: { visible: sprites.filter(sprite => sprite.opacity > .99).length, floors } })
    while (core.events.busy) await new Promise(r => setTimeout(r, 100))
    states.push({ final: core.events.state })
  } finally { observer.close(); await core.events.cancel(); writeFileSync(join(directory, 'visual-result.json'), JSON.stringify(states, null, 2)) }
}
