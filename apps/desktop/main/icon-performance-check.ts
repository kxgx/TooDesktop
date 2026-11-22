import { BrowserWindow, nativeImage, type BrowserWindowConstructorOptions } from 'electron'
import { randomUUID } from 'node:crypto'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Store } from '../../../packages/core/store.ts'
import type { DesktopLayout, EventDraft, FallAction, ForceFieldAction, SurfacePayload } from '../../../packages/contracts/index.ts'
import { createAction, motionPresets } from '../../../packages/events/animation.ts'

type Metrics = { updates: number; totalUpdateMs: number; maxUpdateMs: number; styleWrites: number }
type SurfaceFactory = (options: BrowserWindowConstructorOptions, payload: SurfacePayload) => BrowserWindow

export async function runIconPerformanceCheck(
  store: Store,
  directory: string,
  branding: string,
  makeSurface: SurfaceFactory,
  load: (window: BrowserWindow, query?: Record<string, string>) => Promise<void>,
  mediaHandlers: Map<number, (message: any) => void>
) {
  const asset = store.assets().find(item => item.kind === 'video' && (item.durationMs || 0) >= 5000)
  if (!asset) throw new Error('图标性能检查缺少至少 5 秒的视频素材')
  const image = nativeImage.createFromPath(join(branding, 'icon-32.png')).toDataURL()
  if (!image.startsWith('data:image/png;base64,')) throw new Error('图标性能检查无法读取应用图标')

  const bounds = { x: 0, y: 0, width: 4000, height: 2500 }
  const desktop: DesktopLayout = {
    bounds,
    primary: bounds,
    displays: [{ bounds, workArea: bounds, primary: true }],
    iconsVisible: true,
    icons: Array.from({ length: 500 }, (_, index) => ({
      id: `perf-icon-${index}`,
      name: `性能图标 ${index + 1}`,
      x: 20 + index % 20 * 198,
      y: 20 + Math.floor(index / 20) * 98,
      width: 100,
      height: 92,
      imageSize: 48,
      image
    }))
  }
  const action = {
    ...createAction('icons-fall', 250) as FallAction,
    durationMs: 2400,
    staggerMs: 0,
    order: 'center-out' as const,
    style: 'tumble' as const,
    settleAtBottom: true,
    motion: structuredClone(motionPresets.explode.motion)
  }
  const fieldCount=Math.max(0,Math.min(8,Number(process.env.TOO_PERF_FIELDS)||0))
  const fields=Array.from({length:fieldCount},(_,i)=>({...createAction('force-field',250) as ForceFieldAction,durationMs:5000,forceType:(i%3===0?'attract':i%3===1?'repel':'directional') as ForceFieldAction['forceType'],angleDeg:i*45-180,strength:.6}))
  const spec: EventDraft = { id: randomUUID(), name: '500 图标性能检查', assetId: asset.id, durationMs: 7000, fit: 'cover', muted: true, actions: [action,...fields] }
  const surface = makeSurface({ show: false, width: 1920, height: 1080, frame: false, transparent: true }, { kind: 'overlay', spec, asset, desktop })
  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('500 图标性能检查准备超时')), 15000)
      mediaHandlers.set(surface.webContents.id, message => {
        if (message.type === 'ready') { clearTimeout(timer); resolve() }
        if (message.type === 'error') { clearTimeout(timer); reject(new Error(message.error || '性能检查渲染失败')) }
      })
      void load(surface, { 'icon-performance': 'true' }).catch(error => { clearTimeout(timer); reject(error) })
    })
    await surface.webContents.executeJavaScript(`Object.assign(window.__tooIconPerformance, { updates: 0, totalUpdateMs: 0, maxUpdateMs: 0, styleWrites: 0 })`)
    const started = Date.now()
    surface.webContents.send('too:play')
    await new Promise(resolve => setTimeout(resolve, 4200))
    const elapsedMs = Date.now() - started
    const metrics = await surface.webContents.executeJavaScript(`structuredClone(window.__tooIconPerformance)`) as Metrics
    const result = {
      fieldCount, iconCount: desktop.icons.length,
      elapsedMs,
      updates: metrics.updates,
      updatesPerSecond: metrics.updates / elapsedMs * 1000,
      averageUpdateMs: metrics.totalUpdateMs / Math.max(1, metrics.updates),
      maxUpdateMs: metrics.maxUpdateMs,
      styleWrites: metrics.styleWrites
    }
    writeFileSync(join(directory, 'icon-performance-result.json'), JSON.stringify(result, null, 2))
    if (result.updatesPerSecond < 45) throw new Error(`500 图标更新频率过低：${result.updatesPerSecond.toFixed(1)} Hz`)
    if (result.averageUpdateMs > 8) throw new Error(`500 图标平均更新时间过长：${result.averageUpdateMs.toFixed(2)} ms`)
  } finally {
    mediaHandlers.delete(surface.webContents.id)
    if (!surface.isDestroyed()) surface.destroy()
  }
}
