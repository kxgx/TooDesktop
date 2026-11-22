import { EventEmitter } from 'node:events'
import { randomUUID } from 'node:crypto'
import { expect, it, vi } from 'vitest'
import { EventCoordinator, type MediaCallbacks, type NativePort, type Overlay, type OverlayFactory } from '../packages/events/coordinator.ts'
import type { Asset, PublishedEvent } from '../packages/contracts/index.ts'
import { createAction } from '../packages/events/animation.ts'
function deferred<T>() { let resolve!: (value: T) => void, reject!: (error: Error) => void; const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no }); return { promise, resolve, reject } }
const asset: Asset = { id: randomUUID(), name: 'test video', kind: 'video', createdAt: '', bytes: 1, width: 1280, height: 720, durationMs: 5000, url: 'too-asset://test', thumbnail: '', source: 'sample' }
function revision(): PublishedEvent { return { revisionId: randomUUID(), revision: 1, publishedAt: '', spec: { id: randomUUID(), name: 'test event', assetId: asset.id, durationMs: 3000, actions: [], fit: 'cover', muted: true } } }
class TestNative extends EventEmitter implements NativePort {
  started = false
  open = vi.fn(async () => {})
  request = vi.fn(async (_type: string, _fields?: Record<string, unknown>) => { this.started = true; return {} })
  send = vi.fn((type: string) => { if (type === 'cancel' && this.started) { this.started = false; this.emit('restored', { reason: 'cancelled', errors: [] }) } })
  close = vi.fn(() => {})
  waitForRecovery = vi.fn(async () => true)
}
it('forwards the complete mouse recording with exclusive ownership and no implicit desktop reveal', async () => {
  const native = new TestNative(), record = revision(), mouse = createAction('mouse-sequence', 0)
  record.spec.actions = [mouse]
  native.request.mockImplementation(async type => {
    if (type === 'desktop-layout') return { bounds: { x: 0, y: 0, width: 1920, height: 1080 }, primary: { x: 0, y: 0, width: 1920, height: 1080 }, displays: [], iconsVisible: true, icons: [] }
    native.started = true; return {}
  })
  const coordinator = new EventCoordinator('test-only', { prepare: async () => ({ play() {}, close() {} }) }, () => {}, true, () => native)
  await coordinator.trigger(record, asset)
  expect(native.request).toHaveBeenCalledWith('desktop-layout')
  expect(native.request).toHaveBeenCalledWith('start', { spec: expect.objectContaining({ lockDesktop: true, actions: [mouse] }) })
  await coordinator.cancel()
  expect(coordinator.busy).toBe(false)
})
function fixture(factory?: OverlayFactory) {
  const natives: TestNative[] = [], callbacks: MediaCallbacks[] = [], overlays: Overlay[] = []
  const defaultFactory: OverlayFactory = { prepare: async (_spec, _asset, handlers) => { callbacks.push(handlers); const overlay = { play: vi.fn(), close: vi.fn() }; overlays.push(overlay); return overlay } }
  const coordinator = new EventCoordinator('test-only', factory || defaultFactory, () => {}, false, () => { const native = new TestNative(); natives.push(native); return native })
  return { coordinator, natives, callbacks, overlays }
}
it('keeps music click-through and leaves real Shell icons owned by Explorer', async () => {
  const native = new TestNative()
  const bounds = { x: -1920, y: 0, width: 3840, height: 1080 }
  native.request.mockImplementation(async type => {
    if (type === 'desktop-layout') return { bounds, primary: { x: 0, y: 0, width: 1920, height: 1080 }, displays: [], iconsVisible: true, icons: [] }
    native.started = true; return {}
  })
  const c = new EventCoordinator('test-only', { prepare: async () => ({ handle: 123, play() {}, close() {} }) }, () => {}, true, () => native)
  await c.trigger(revision(), asset, false, [asset], { music: { outfitName: 'test', targets: [bounds], reduceMotion: false } })
  expect(native.request).toHaveBeenCalledWith('attach-desktop-visual', { hwnd: 123, ownerPid: process.pid, rect: bounds })
  expect(native.request).toHaveBeenCalledWith('start', { spec: expect.objectContaining({ lockDesktop: false, actions: [] }) })
  expect(c.state.kind).toBe('music')
  await c.cancel()
  expect(c.state.phase).toBe('idle')
})
it('cancels media preparation immediately and never starts native input ownership', async () => {
  let entered = false, closed = false
  const f = fixture({ prepare: async (_spec, _asset, _callbacks, signal) => {
    entered = true
    return new Promise((_resolve, reject) => signal.addEventListener('abort', () => { closed = true; reject(new DOMException('cancelled', 'AbortError')) }, { once: true }))
  } })
  const trigger = f.coordinator.trigger(revision(), asset)
  await vi.waitFor(() => expect(entered).toBe(true))
  await f.coordinator.cancel(); await trigger
  expect(closed).toBe(true); expect(f.natives[0].request).not.toHaveBeenCalled()
  expect(f.coordinator.state.phase).toBe('idle'); expect(f.coordinator.busy).toBe(false)
})
it('owns a full desktop game and its separate controls without mouse locking or desktop mutations',async()=>{
 const native=new TestNative(),show=vi.fn(),close=vi.fn(),publish=vi.fn(),rect={x:-1440,y:-900,width:1440,height:2560},controls={x:-1040,y:1400,width:640,height:178}
 const c=new EventCoordinator('fixture',{prepare:async()=>({handle:111,desktopRect:rect,desktopChildren:[{handle:112,rect:controls,show}],showOnDesktop:vi.fn(),play:vi.fn(),close,rpsState:publish})},()=>{},true,()=>native)
 const state={available:true,phase:'preparing' as const,sessionId:randomUUID(),roundId:null,round:0,score:{player:0,tuling:0,ties:0},clip:'idle' as const}
 await c.trigger(revision(),asset,false,[asset],{game:{state,displayId:'second',media:[{...asset,outfitId:'shirt-v1',entryMs:0,idleMs:0,subtitles:[]}],volume:50}})
 expect(native.request).toHaveBeenCalledWith('attach-desktop-visual',expect.objectContaining({hwnd:111,rect}))
 expect(native.request).toHaveBeenCalledWith('attach-interaction',expect.objectContaining({hwnd:112,rect:controls}))
 expect(native.request).toHaveBeenCalledWith('start',{spec:expect.objectContaining({lockDesktop:false,actions:[]})});expect(native.request).not.toHaveBeenCalledWith('desktop-layout');expect(show).toHaveBeenCalledTimes(1);expect(c.state.kind).toBe('rps');c.rpsState(state);expect(publish).toHaveBeenCalledWith(state);await c.cancel();expect(close).toHaveBeenCalledTimes(1)
})
it('ignores all late media/native callbacks belonging to an already restored event', async () => {
  const f = fixture(), first = revision(), second = revision()
  await f.coordinator.trigger(first, asset); await f.coordinator.cancel()
  await f.coordinator.trigger(second, asset)
  f.callbacks[0].progress(2000); f.callbacks[0].ended(); f.callbacks[0].error('late media failure')
  f.natives[0].emit('restored', { reason: 'timeout', errors: [] }); f.natives[0].emit('closed', 0)
  await Promise.resolve()
  expect(f.coordinator.state.revisionId).toBe(second.revisionId); expect(f.coordinator.state.phase).toBe('running'); expect(f.coordinator.state.currentMs).toBe(0)
  expect(f.overlays[1].close).not.toHaveBeenCalled()
  await f.coordinator.cancel()
})
it('keeps repeated cancellation pending until the same native recovery is confirmed', async () => {
  const f = fixture(), recovery = deferred<boolean>()
  await f.coordinator.trigger(revision(), asset)
  f.natives[0].waitForRecovery.mockImplementation(() => recovery.promise)
  let firstDone = false, secondDone = false
  const first = f.coordinator.cancel().then(() => { firstDone = true }), second = f.coordinator.cancel().then(() => { secondDone = true })
  await vi.waitFor(() => expect(f.natives[0].waitForRecovery).toHaveBeenCalledOnce())
  expect(firstDone || secondDone).toBe(false); expect(f.coordinator.busy).toBe(true)
  recovery.resolve(true); await Promise.all([first, second])
  expect(f.natives[0].close).toHaveBeenCalledOnce(); expect(f.coordinator.state.phase).toBe('idle')
})
it('closes a late prepared overlay without changing a newer active event', async () => {
  const late = deferred<Overlay>(), stale = { play: vi.fn(), close: vi.fn() }; let count = 0
  const f = fixture({ prepare: async () => ++count === 1 ? late.promise : { play() {}, close() {} } })
  const first = f.coordinator.trigger(revision(), asset)
  await vi.waitFor(() => expect(count).toBe(1)); await f.coordinator.cancel()
  const second = revision(); await f.coordinator.trigger(second, asset)
  late.resolve(stale); await first
  expect(stale.play).not.toHaveBeenCalled(); expect(stale.close).toHaveBeenCalledOnce()
  expect(f.coordinator.state.revisionId).toBe(second.revisionId); expect(f.coordinator.state.phase).toBe('running')
  await f.coordinator.cancel()
})
it('returns a native startup failure to its caller rather than acknowledging a failed event', async () => {
  const native = new TestNative()
  native.open.mockImplementation(async () => { const error = new Error('native missing'); native.emit('fault', error); native.emit('closed'); throw error })
  const coordinator = new EventCoordinator('missing', { prepare: async () => { throw new Error('must not prepare media') } }, () => {}, false, () => native)
  await expect(coordinator.trigger(revision(), asset)).rejects.toThrow('native missing')
  expect(coordinator.state.phase).toBe('failed'); expect(coordinator.busy).toBe(false)
  expect(coordinator.state.error).toBe('native missing')
})
it('reports a rejected native start without inventing a recovery timeout', async () => {
  const native = new TestNative()
  native.request.mockRejectedValue(new Error('input_unavailable:5'))
  native.send.mockImplementation(type => { if (type === 'cancel') native.emit('restored', { reason: 'cancelled', errors: [] }) })
  const coordinator = new EventCoordinator('test', { prepare: async () => ({ play() {}, close() {} }) }, () => {}, false, () => native)
  await expect(coordinator.trigger(revision(), asset)).rejects.toThrow('input_unavailable:5')
  expect(coordinator.state.error).toBe('input_unavailable:5')
  expect(coordinator.busy).toBe(false)
})
it('attaches the media window to the desktop before acquiring input', async () => {
  const native = new TestNative(), overlay = { handle: 123, play: vi.fn(), close: vi.fn() }
  const coordinator = new EventCoordinator('test', { prepare: async () => overlay }, () => {}, false, () => native)
  await coordinator.trigger(revision(), asset)
  expect(native.request.mock.calls.map(call => call[0])).toEqual(['attach-wallpaper', 'start'])
  expect(native.request.mock.calls[1][1]).toMatchObject({ spec: { excludePid: 0 } })
  expect(overlay.play).toHaveBeenCalledOnce()
  await coordinator.cancel()
})
it('refuses an event whose media window cannot enter the desktop layer', async () => {
  const native = new TestNative(), overlay = { handle: 123, play: vi.fn(), close: vi.fn() }
  native.request.mockRejectedValueOnce(new Error('wallpaper_layer_unavailable'))
  const coordinator = new EventCoordinator('test', { prepare: async () => overlay }, () => {}, false, () => native)
  await expect(coordinator.trigger(revision(), asset)).rejects.toThrow('wallpaper_layer_unavailable')
  expect(native.request).toHaveBeenCalledOnce(); expect(overlay.play).not.toHaveBeenCalled(); expect(overlay.close).toHaveBeenCalledOnce()
  expect(coordinator.busy).toBe(false)
})
it('synchronizes Electron visibility after attaching, then repairs bounds before native actions', async () => {
  const order: string[] = [], native = new TestNative()
  native.request.mockImplementation(async type => { native.started = true; order.push(type); return {} })
  const coordinator = new EventCoordinator('test', { prepare: async () => ({ handle: 123, showOnDesktop() { order.push('show') }, play() { order.push('play') }, close() {} }) }, () => {}, false, () => native)
  await coordinator.trigger(revision(), asset)
  expect(order).toEqual(['attach-wallpaper', 'show', 'attach-wallpaper', 'start', 'play'])
  await coordinator.cancel()
})
it('aborts without starting desktop actions if the post-show coordinate repair fails', async () => {
  const native = new TestNative(), play = vi.fn(), close = vi.fn()
  native.request.mockResolvedValueOnce({}).mockRejectedValueOnce(new Error('bounds_repair_failed'))
  const coordinator = new EventCoordinator('test', { prepare: async () => ({ handle: 123, showOnDesktop() {}, play, close }) }, () => {}, false, () => native)
  await expect(coordinator.trigger(revision(), asset)).rejects.toThrow('bounds_repair_failed')
  expect(play).not.toHaveBeenCalled(); expect(close).toHaveBeenCalledOnce(); expect(coordinator.busy).toBe(false)
  expect(native.request.mock.calls.map(c => c[0])).toEqual(['attach-wallpaper', 'attach-wallpaper'])
})
it('reveals the desktop for this invocation without modifying the published choreography', async () => {
  const native = new TestNative(), published = revision(), original = structuredClone(published), prepare = vi.fn(async () => ({ play() {}, close() {} }))
  const coordinator = new EventCoordinator('test', { prepare }, () => {}, false, () => native)
  await coordinator.trigger(published, asset, true)
  expect(native.request.mock.calls[0][1]).toMatchObject({ spec: { actions: [{ kind: 'show-desktop', atMs: 0 }] } })
  expect(published).toEqual(original)
  await coordinator.cancel()
  await coordinator.trigger(published, asset)
  expect(native.request.mock.calls[1][1]).toMatchObject({ spec: { actions: [] } })
  await coordinator.cancel()
})
it('prepares real icon imagery before starting and keeps originals hidden during compositing', async () => {
  const native = new TestNative(), desktop = { bounds: { x: 0, y: -100, width: 1000, height: 1000 }, primary: { x: 0, y: 0, width: 1000, height: 900 }, iconsVisible: true, icons: [] }
  native.request.mockImplementation(async type => { native.started = true; return type === 'desktop-layout' ? desktop : {} })
  const prepare = vi.fn(async () => ({ handle: 123, play() {}, close() {} }))
  const event = revision(); event.spec.actions = [createAction('icons-fall', 0), createAction('show-icons', 1500)]
  const coordinator = new EventCoordinator('test', { prepare }, () => {}, true, () => native)
  const sequenceAssets = [asset, { ...asset, id: randomUUID() }]
  await coordinator.trigger(event, asset, false, sequenceAssets)
  expect(native.request.mock.calls.map(c => c[0])).toEqual(['desktop-layout', 'attach-wallpaper', 'start'])
  expect((prepare.mock.calls[0] as unknown[])[5]).toEqual(sequenceAssets)
  expect((prepare.mock.calls[0] as unknown[])[6]).toBeUndefined()
  expect(native.request.mock.calls[1][1]).toMatchObject({ virtualDesktop: true })
  expect(native.request.mock.calls[2][1]).toMatchObject({ spec: { lockDesktop: true, actions: [{ kind: 'icons-fall' }, { kind: 'hide-icons' }] } })
  await coordinator.cancel()
})
it('rejects a cascade that cannot finish before the event deadline without touching the desktop', async () => {
  const native = new TestNative(), prepare = vi.fn(async () => ({ play() {}, close() {} })), event = revision()
  event.spec.actions = [{ ...createAction('icons-fall', 0), durationMs: 1000, staggerMs: 2000 } as any]
  native.request.mockResolvedValue({ bounds: { x: 0, y: 0, width: 1000, height: 1000 }, primary: { x: 0, y: 0, width: 1000, height: 1000 }, iconsVisible: true, icons: Array.from({ length: 3 }, (_, n) => ({ id: String(n), name: '', x: n * 60, y: 0, width: 50, height: 80, imageSize: 48, image: 'data:image/png;base64,' })) })
  const coordinator = new EventCoordinator('test', { prepare }, () => {}, true, () => native)
  await expect(coordinator.trigger(event, asset)).rejects.toThrow('超出演出时长')
  expect(prepare).not.toHaveBeenCalled(); expect(native.request).toHaveBeenCalledOnce(); expect(coordinator.busy).toBe(false)
})

it('forwards the complete owned-window animation to the native timeline', async () => {
  const f = fixture(), event = revision()
  const actions = [createAction('window-open', 0), createAction('window-move', 1000)]
  event.spec.actions = actions.map(action=>({...action,trackId:'editor-only-track'}))
  await f.coordinator.trigger(event, asset)
  expect(f.natives[0].request).toHaveBeenCalledWith('start', expect.objectContaining({ spec: expect.objectContaining({ actions }) }))
  await f.coordinator.cancel()
})

it('prepares real icon compositing for force-only scripts and translates only the native hide marker',async()=>{
 const native=new TestNative(),record=revision(),field=createAction('force-field',0),shown=createAction('show-icons',1000)
 record.spec.actions=[field,shown]
 const desktop={bounds:{x:0,y:0,width:1920,height:1080},primary:{x:0,y:0,width:1920,height:1080},displays:[],iconsVisible:true,icons:[]}
 native.request.mockImplementation(async type=>{if(type==='desktop-layout')return desktop;native.started=true;return {}})
 const prepare=vi.fn(async()=>({play(){},close(){}})),coordinator=new EventCoordinator('test-only',{prepare},()=>{},false,()=>native)
 await coordinator.trigger(record,asset)
 expect(native.request).toHaveBeenCalledWith('desktop-layout')
 expect(prepare.mock.calls[0]).toEqual(expect.arrayContaining([expect.objectContaining({actions:[field,shown]}),desktop]))
 expect(native.request).toHaveBeenCalledWith('start',{spec:expect.objectContaining({actions:[{id:field.id,atMs:0,kind:'icons-fall'},{id:shown.id,atMs:1000,kind:'hide-icons'}]})})
 await coordinator.cancel()
})
