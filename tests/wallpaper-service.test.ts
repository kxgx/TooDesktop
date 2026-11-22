import { it, expect, vi } from 'vitest'
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { Store } from '../packages/core/store.ts'
import { Application } from '../packages/core/application.ts'
import type { WallpaperBackend } from '../packages/integrations/lively.ts'
async function fixture() {
  const root = mkdtempSync(join(tmpdir(), 'too-service-test-')), store = new Store(join(root, 'data'))
  const file = join(root, 'test.png'); writeFileSync(file, 'test fixture')
  const a = await store.importFile(file, async () => ({ width: 20, height: 20, durationMs: null, thumbnail: Buffer.from('a') }))
  const b = await store.importFile(file, async () => ({ width: 20, height: 20, durationMs: null, thumbnail: Buffer.from('b') }))
  const backend: WallpaperBackend = { ensure: vi.fn(async () => {}), close: vi.fn(async () => {}), apply: vi.fn(async () => {}), stop: vi.fn(async () => {}), settings: vi.fn(async () => {}) }
  const diagnostics = { record: vi.fn(), copy: vi.fn(async () => ({ copied: true })), open: vi.fn(async () => {}) }
  const app = new Application(store, backend, join(root, 'unavailable-native.exe'), join(root, 'unavailable-lively.exe'), { prepare: async () => { throw new Error('unused in wallpaper tests') } }, () => {}, async () => {}, async () => {}, true, diagnostics, () => [
    { id: 'primary', index: 1, name: '主屏幕', primary: true, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
    { id: 'secondary', index: 2, name: '副屏幕', primary: false, bounds: { x: 1920, y: 0, width: 1280, height: 1024 }, scaleFactor: 1 }
  ])
  return { root, store, a, b, backend, app, diagnostics, async cleanup() { await app.close(); rmSync(root, { recursive: true, force: true }) } }
}
it('prepares all applied outfit media once and leaves same-outfit rotation uncovered',async()=>{
 const f=await fixture(),release=vi.fn(),begin=vi.fn(async()=>release);let readyGroup:string|undefined
 try{
   f.app.setDesktopLoading({begin})
   f.backend.isPrepared=vi.fn(async plan=>Boolean(plan.group&&readyGroup===plan.group.id))
   vi.mocked(f.backend.apply).mockImplementation(async plan=>{readyGroup=plan.group?.id})
   for(const a of [f.a,f.b])expect((await f.app.request({type:'desktop.outfit.assign',item:{kind:'asset',id:a.id},outfitId:'shirt-v1'})).ok).toBe(true)
   expect((await f.app.request({type:'desktop.outfit.apply',outfitId:'shirt-v1',target:{scope:'duplicate'}})).ok).toBe(true)
   expect(begin).toHaveBeenCalledOnce();expect(release).toHaveBeenCalledOnce()
   expect(f.backend.apply).toHaveBeenLastCalledWith(expect.objectContaining({group:expect.objectContaining({id:'shirt-v1',media:expect.arrayContaining([{path:f.store.assetPath(f.a.id),kind:'image'},{path:f.store.assetPath(f.b.id),kind:'image'}])})}))
   await f.app.request({type:'desktop.next',mode:'tuling',direction:'next'});await f.app.request({type:'desktop.next',mode:'tuling',direction:'next'})
   expect(begin).toHaveBeenCalledOnce();expect(f.app.snapshot().desktop.profiles.tuling.current?.id).toBe(f.store.assets()[0].id)
   await f.app.request({type:'desktop.outfit.select',outfitId:'forest-v1'});await f.app.request({type:'desktop.settings',mode:'tuling',patch:{volume:25}})
   expect(begin).toHaveBeenCalledOnce()
   await f.app.request({type:'desktop.outfit.assign',item:{kind:'asset',id:f.b.id},outfitId:'forest-v1'})
   expect((await f.app.request({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate'}})).ok).toBe(true)
   expect(begin).toHaveBeenCalledTimes(2);expect(release).toHaveBeenCalledTimes(2)
   expect(f.backend.apply).toHaveBeenLastCalledWith(expect.objectContaining({group:expect.objectContaining({id:'forest-v1',media:[{path:f.store.assetPath(f.b.id),kind:'image'}]})}))
   await f.app.request({type:'wallpaper.apply',assetId:f.a.id});await f.app.request({type:'wallpaper.apply',assetId:f.b.id})
   expect(begin).toHaveBeenCalledTimes(4);expect(f.backend.apply).toHaveBeenLastCalledWith(expect.not.objectContaining({group:expect.anything()}))
 }finally{await f.cleanup()}
})
it('does not commit a failed outfit preload and releases every preparation cover',async()=>{
 const f=await fixture(),release=vi.fn(),begin=vi.fn(async()=>release)
 try{
   f.app.setDesktopLoading({begin})
   await f.app.request({type:'wallpaper.apply',assetId:f.a.id})
   await f.app.request({type:'desktop.outfit.assign',item:{kind:'asset',id:f.b.id},outfitId:'forest-v1'})
   const before=f.app.snapshot().desktop
   vi.mocked(f.backend.apply).mockRejectedValueOnce(new Error('video decode failed'))
   expect((await f.app.request({type:'desktop.outfit.apply',outfitId:'forest-v1',target:{scope:'duplicate'}})).ok).toBe(false)
   expect(f.app.snapshot().desktop).toEqual(before)
   expect(release).toHaveBeenCalledTimes(begin.mock.calls.length)
 }finally{await f.cleanup()}
})
it('starts the engine without a saved wallpaper and closes it when the application exits', async () => {
  const f = await fixture()
  try {
    await f.app.start()
    expect(f.backend.ensure).toHaveBeenCalledOnce()
    expect(f.backend.apply).not.toHaveBeenCalled()
    expect(f.app.snapshot().health[1].status).toBe('ready')
  } finally { await f.cleanup() }
  expect(f.backend.close).toHaveBeenCalledOnce()
})
it('reports engine startup failures without presenting a successful connection', async () => {
  const f = await fixture()
  try {
    vi.mocked(f.backend.ensure).mockRejectedValue(new Error('engine profile conflict'))
    await f.app.start()
    expect(f.app.snapshot().health[1].status).toBe('error')
    expect(f.backend.apply).not.toHaveBeenCalled()
    expect(f.diagnostics.record).toHaveBeenCalledWith('error', 'application', '后台组件初始化失败', expect.any(Object))
  } finally { await f.cleanup() }
})
it('routes copy and open-log requests through the diagnostic port', async () => {
  const f = await fixture()
  try {
    expect((await f.app.request({ type: 'app.copy-diagnostics' })).ok).toBe(true)
    expect(f.diagnostics.copy).toHaveBeenCalledWith(f.app.snapshot())
    expect((await f.app.request({ type: 'app.open-logs' })).ok).toBe(true)
    expect(f.diagnostics.open).toHaveBeenCalledOnce()
  } finally { await f.cleanup() }
})
it('keeps the last successfully applied wallpaper when the next backend application fails', async () => {
  const f = await fixture()
  try {
    expect((await f.app.request({ type: 'wallpaper.apply', assetId: f.a.id })).ok).toBe(true)
    vi.mocked(f.backend.apply).mockRejectedValueOnce(new Error('player failed'))
    expect((await f.app.request({ type: 'wallpaper.apply', assetId: f.b.id })).ok).toBe(false)
    expect(f.store.settings().wallpaperId).toBe(f.a.id)
    expect(f.backend.apply).toHaveBeenLastCalledWith(expect.objectContaining({ layout: 'per', monitors: [1, 2], targets: [{ path: f.store.assetPath(f.a.id), monitor: 1 }] }))
  } finally { await f.cleanup() }
})
it('applies duplicate, span, and independent per-display wallpaper plans', async () => {
  const f = await fixture()
  try {
    await f.app.request({ type: 'wallpaper.apply', assetId: f.a.id, displayId: 'primary' })
    await f.app.request({ type: 'wallpaper.settings', patch: { wallpaperLayout: 'duplicate', wallpaperFit: 'contain' } })
    expect(f.backend.apply).toHaveBeenLastCalledWith({ layout: 'duplicate', fit: 'contain', monitors: [1, 2], targets: [{ path: f.store.assetPath(f.a.id) }], signal:expect.any(AbortSignal) })
    await f.app.request({ type: 'wallpaper.settings', patch: { wallpaperLayout: 'span', wallpaperFit: 'stretch' } })
    expect(f.backend.apply).toHaveBeenLastCalledWith({ layout: 'span', fit: 'stretch', monitors: [1, 2], targets: [{ path: f.store.assetPath(f.a.id) }], signal:expect.any(AbortSignal) })
    await f.app.request({ type: 'wallpaper.settings', patch: { wallpaperLayout: 'per-display', wallpaperDisplayId: 'primary' } })
    await f.app.request({ type: 'wallpaper.apply', assetId: f.b.id, displayId: 'secondary' })
    expect(f.backend.apply).toHaveBeenLastCalledWith({ layout: 'per', fit: 'stretch', monitors: [1, 2], targets: [{ path: f.store.assetPath(f.a.id), monitor: 1 }, { path: f.store.assetPath(f.b.id), monitor: 2 }],signal:expect.any(AbortSignal) })
    expect(f.store.settings().wallpaperAssignments).toEqual([{ displayId: 'primary', assetId: f.a.id }, { displayId: 'secondary', assetId: f.b.id }])
  } finally { await f.cleanup() }
})
it('rejects concurrent desktop commands while waiting for the real backend', async () => {
  const f = await fixture()
  try {
    let release!: () => void
    vi.mocked(f.backend.apply).mockImplementationOnce(() => new Promise(resolve => { release = resolve }))
    const applying = f.app.request({ type: 'wallpaper.apply', assetId: f.a.id })
    const competing = await f.app.request({ type: 'wallpaper.stop' })
    expect(competing.ok).toBe(false); if (!competing.ok) expect(competing.code).toBe('busy')
    release(); expect((await applying).ok).toBe(true)
  } finally { await f.cleanup() }
})
it('rotates one wallpaper per interval and suspends rotation while an event owns the desktop', async () => {
  vi.useFakeTimers(); const f = await fixture()
  try {
    await f.app.request({ type: 'wallpaper.apply', assetId: f.a.id })
    await f.app.request({ type: 'wallpaper.settings', patch: { rotationIds: [f.a.id, f.b.id], rotationMinutes: 1 } })
    await vi.advanceTimersByTimeAsync(61000)
    expect(f.store.settings().wallpaperId).toBe(f.b.id)
    const busy = vi.spyOn(f.app.events, 'busy', 'get').mockReturnValue(true)
    await vi.advanceTimersByTimeAsync(61000)
    expect(f.store.settings().wallpaperId).toBe(f.b.id)
    busy.mockRestore()
    await vi.advanceTimersByTimeAsync(1000)
    expect(f.store.settings().wallpaperId).toBe(f.b.id)
  } finally { await f.cleanup(); vi.useRealTimers() }
})
