import { NativeClient } from '../integrations/native.ts'
import { AppError } from '../core/store.ts'
import { desktopLayoutSchema, type DesktopLayout, type Asset, type EventDraft, type EventState, type PublishedEvent } from '../contracts/index.ts'
import { dragStarts, hitSceneIcon } from './mouse.ts'
import { actionSpan, sortedActions, createAction, createIconScenePlayer } from './animation.ts'
import type { DiagnosticDetails, DiagnosticLevel } from '../core/diagnostics.ts'
import type { DesktopLoadingPort } from '../core/desktop-loading.ts'
import type { MusicPresentation, MusicPulse, RpsPresentation, RpsState } from '../contracts/index.ts'

export interface Overlay { handle?: number; /** Process owning the surface windows: the desktop host in normal runs. */ ownerPid?: number; desktopRect?:{x:number;y:number;width:number;height:number}; desktopChildren?:{handle:number;rect:{x:number;y:number;width:number;height:number};show():void|Promise<void>}[]; showOnDesktop?(): void|Promise<void>; play(): void; close(): void; musicPulse?(pulse:MusicPulse):void; rpsState?(state:RpsState):void }
export interface MediaCallbacks { progress(ms: number): void; ended(): void; error(message: string): void; waiting?(waiting:boolean): void }
export interface OverlayFactory { prepare(spec: EventDraft, asset: Asset, callbacks: MediaCallbacks, signal: AbortSignal, desktop?: DesktopLayout, assets?: Asset[], music?:MusicPresentation, game?:RpsPresentation): Promise<Overlay> }
export interface NativePort {
  on(event: string, handler: (...args: any[]) => void): unknown
  open(): Promise<void>; request(type: string, fields?: Record<string, unknown>): Promise<unknown>
  send(type: string, fields?: Record<string, unknown>): void; close(): void; waitForRecovery(): Promise<boolean>
}
type RestoreReport = { reason: string; errors: string[] }
type Session = {
  native: NativePort; abort: AbortController; overlay?: Overlay; heartbeat?: NodeJS.Timeout; releaseLoading?: () => void
  bufferAbort?: AbortController; releaseBuffer?: () => void
  cancelled: boolean; finishing: boolean; nativeStarted: boolean; cleanup?: Promise<void>
  restored: Promise<RestoreReport>; resolveRestored: (value: RestoreReport) => void
}
export class EventCoordinator {
  state: EventState = { phase: 'idle' }
  loading?: DesktopLoadingPort
  private session?: Session
  constructor(private executable: string, private overlays: OverlayFactory, private changed: () => void, private lockDesktop = true, private createNative?: (executable: string) => NativePort, private report: (level: DiagnosticLevel, message: string, details?: DiagnosticDetails) => void = () => {}) {}
  get busy() { return !!this.session }
  private owns(session: Session) { return this.session === session && !session.finishing }
  musicPulse(pulse:MusicPulse){this.session?.overlay?.musicPulse?.(pulse)}
  rpsState(state:RpsState){if(this.state.kind==='rps')this.session?.overlay?.rpsState?.(state)}
  async trigger(revision: PublishedEvent, asset: Asset, revealDesktop = false, assets?: Asset[], options?:{music:MusicPresentation;game?:never}|{game:RpsPresentation;music?:never}) {
    if (this.busy) throw new AppError('busy', '已有触发壁纸正在运行，请等待演出结束')
    if (revealDesktop && revision.spec.actions.length >= 64 && !revision.spec.actions.some(a => a.kind === 'show-desktop' && a.atMs === 0)) throw new AppError('timeline_limit', '显示桌面需要一个动作位置，请先在编辑器中腾出一个动作')
    if(options?.game&&(revealDesktop||revision.spec.actions.length))throw new AppError('invalid_game','小游戏不能控制桌面输入或窗口')
    const native = this.createNative?.(this.executable) ?? new NativeClient(this.executable, options?.music||options?.game ? 'pipe' : undefined)
    let resolveRestored!: Session['resolveRestored']
    const restored = new Promise<RestoreReport>(resolve => { resolveRestored = resolve })
    const session: Session = this.session = { native, abort: new AbortController(), cancelled: false, finishing: false, nativeStarted: false, restored, resolveRestored }
    const spec = structuredClone(revision.spec)
    this.report('info', '开始准备触发壁纸', { durationMs: spec.durationMs, actions: spec.actions.length, revealDesktop })
    if (revealDesktop && !spec.actions.some(a => a.kind === 'show-desktop' && a.atMs === 0)) spec.actions.unshift(createAction('show-desktop', 0))
    this.state = { phase: 'preparing', ...(options?.music?{kind:'music' as const}:options?.game?{kind:'rps' as const}:{}), name: spec.name, revisionId: revision.revisionId, durationMs: spec.durationMs, currentMs: 0 }; this.changed()
    native.on('restored', (message: RestoreReport) => { resolveRestored(message); void this.finish(session, message.reason, message.errors) })
    native.on('fault', (error: Error) => { void this.finish(session, error.message, [error.message]) })
    native.on('closed', () => { if (this.owns(session)) void this.finish(session, '原生进程意外退出；守护进程正在恢复桌面', ['native_exit']) })
    try {
      session.releaseLoading = options?.game?undefined:await this.loading?.begin(undefined, session.abort.signal)
      if (!this.owns(session)) { session.releaseLoading?.(); await session.cleanup; return }
      await native.open()
      if (!this.owns(session)) { await session.cleanup; if (!session.cancelled) throw new AppError('prepare_failed', '演出准备期间原生运行器已终止'); return }
      let desktop: DesktopLayout | undefined
      if (options?.music || spec.actions.some(a => a.kind === 'force-field' || a.kind === 'icons-fall' || a.kind === 'mouse-sequence')) {
        const layoutStarted = performance.now()
        desktop = desktopLayoutSchema.parse(await native.request('desktop-layout'))
        this.report('info', '桌面图标准备完成', { icons: desktop.icons.length, elapsedMs: Math.round(performance.now() - layoutStarted), encodedImageBytes: desktop.icons.reduce((total, icon) => total + icon.image.length, 0) })
        for (const action of spec.actions) if (action.atMs + actionSpan(action, desktop) > spec.durationMs) throw new AppError('timeline_overflow', '按当前桌面图标数量，掉落动画超出演出时长；请缩小区域、缩短间隔或延长演出')
      }
      if (desktop) {
        const scene = createIconScenePlayer(spec.actions, desktop)
        for (const a of spec.actions) if (a.kind === 'mouse-sequence') for (const i of dragStarts(a.points, desktop.bounds.width, desktop.bounds.height)) {
          const point = a.points[i]
          if (hitSceneIcon(point, desktop, scene.evaluate(a.atMs + point.ms).icons)) throw new AppError('mouse_drag_origin', '框选起点覆盖了当前桌面图标，请从空白处重新录制鼠标操作。')
        }
      }
      if (!this.owns(session)) { await session.cleanup; return }
      let lastUiUpdate = -100
      const overlay = await this.overlays.prepare(spec, asset, {
        progress: ms => {
          if (!this.owns(session) || this.state.phase !== 'running') return
          const currentMs = Math.min(spec.durationMs, Math.round(ms))
          native.send('progress', { currentMs })
          if (!options?.music && !options?.game && currentMs - lastUiUpdate >= 100) { lastUiUpdate = currentMs; this.state.currentMs = currentMs; this.changed() }
        },
        ended: () => { if (!options?.game && this.owns(session) && this.state.phase === 'running') native.send('progress', { currentMs: spec.durationMs }) },
        error: message => { void this.finish(session, message, [message]) },
        waiting: waiting => {
          if (options?.game || !this.owns(session) || this.state.phase !== 'running' || !this.loading) return
          if (!waiting) { session.bufferAbort?.abort(); session.bufferAbort = undefined; session.releaseBuffer?.(); session.releaseBuffer = undefined; return }
          if (session.bufferAbort) return
          const abort = session.bufferAbort = new AbortController()
          void this.loading.begin(undefined, abort.signal).then(release => {
            if (!this.owns(session) || abort.signal.aborted || session.bufferAbort !== abort) release()
            else session.releaseBuffer = release
          }).catch(error => this.report('error', '演出加载画面无法显示', { error }))
        }
      }, session.abort.signal, desktop, assets, options?.music, options?.game)
      session.overlay = overlay
      if (!this.owns(session)) { overlay.close(); await session.cleanup; if (!session.cancelled) throw new AppError('prepare_failed', '演出准备期间播放窗口已终止'); return }
      if (overlay.handle !== undefined) {
        if(options?.game&&!overlay.desktopRect)throw Error('小游戏缺少桌面位置')
        const ownerPid = overlay.ownerPid ?? process.pid
        const attachment = options?.game?{hwnd:overlay.handle,ownerPid,rect:overlay.desktopRect,show:true}:options?.music&&desktop?{hwnd:overlay.handle,ownerPid,rect:desktop.bounds}:{ hwnd: overlay.handle, ownerPid, virtualDesktop: !!desktop }
        const attachmentType=options?.game||options?.music?'attach-desktop-visual':'attach-wallpaper'
        await native.request(attachmentType, attachment)
        if (!this.owns(session)) { await session.cleanup; return }
        // Tell Chromium the surface is visible only AFTER it is a desktop child.
        // Electron's show operation can reposition it using old top-level bounds;
        // repair physical coordinates before starting playback or desktop actions.
        await overlay.showOnDesktop?.()
        if (overlay.showOnDesktop) await native.request(attachmentType, attachment)
        for(const child of overlay.desktopChildren||[]){
          if(!this.owns(session)){await session.cleanup;return}
          const fields={hwnd:child.handle,ownerPid,rect:child.rect,show:true}
          await native.request('attach-interaction',fields)
          if(!this.owns(session)){await session.cleanup;return}
          await child.show();await native.request('attach-interaction',fields)
        }
      }
      if (!this.owns(session)) { await session.cleanup; return }
      session.nativeStarted = true
      let compositing = false
      const actions = sortedActions(spec.actions).map(action => { if (action.kind === 'icons-fall' || action.kind === 'force-field') compositing = true; if (action.kind.startsWith('window-') || action.kind === 'mouse-sequence') { const { trackId: _trackId, ...nativeAction } = action; return nativeAction };  return { id: action.id, atMs: action.atMs, kind: action.kind === 'force-field' ? 'icons-fall' : compositing && action.kind === 'show-icons' ? 'hide-icons' : action.kind } })
      await native.request('start', { spec: { durationMs: spec.durationMs, actions, excludePid: overlay.handle === undefined ? process.pid : 0, lockDesktop: options?.music||options?.game ? false : this.lockDesktop } })
      if (!this.owns(session)) { await session.cleanup; if (!session.cancelled) throw new AppError('prepare_failed', '演出启动期间原生运行器已终止'); return }
      session.heartbeat = setInterval(() => native.send('heartbeat'), 300)
      session.releaseLoading?.(); session.releaseLoading = undefined
      this.state.phase = 'running'; this.changed(); overlay.play()
      this.report('info', '触发壁纸开始播放', { durationMs: spec.durationMs, compositing })
    } catch (error) {
      if (session.cancelled) { await session.cleanup; return }
      await this.finish(session, '准备失败', [error instanceof Error ? error.message : String(error)])
      this.report('error', '触发壁纸准备失败', { error })
      throw error
    }
  }
  async cancel() {
    const session = this.session
    if (!session) return
    session.cancelled = true
    await this.finish(session, 'cancelled')
  }
  private finish(session: Session, reason: string, errors: string[] = []): Promise<void> {
    if (session.cleanup) return session.cleanup
    if (this.session !== session) return Promise.resolve()
    session.finishing = true
    this.state.phase = 'restoring'; this.changed()
    clearInterval(session.heartbeat)
    // Assign ownership of cleanup before abort/stdio callbacks can reenter this method.
    session.cleanup = Promise.resolve().then(async () => {
      session.abort.abort()
      session.releaseLoading?.(); session.releaseLoading = undefined
      session.bufferAbort?.abort(); session.bufferAbort = undefined; session.releaseBuffer?.(); session.releaseBuffer = undefined
      session.native.send('cancel')
      if (session.nativeStarted) {
        let timer: NodeJS.Timeout | undefined
        const report = await Promise.race([session.restored, new Promise<RestoreReport>(resolve => { timer = setTimeout(() => resolve({ reason: 'restore_timeout', errors: ['未收到原生恢复确认，守护进程将继续清理'] }), 2500) })])
        clearTimeout(timer)
        errors = [...new Set([...errors, ...report.errors])]
      }
      session.overlay?.close()
      session.native.close()
      if (!await session.native.waitForRecovery()) {
        this.state = { phase: 'failed', error: '桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。' }; this.changed(); return
      }
      this.session = undefined
      const normal = ['completed', 'cancelled'].includes(reason)
      const reasons: Record<string, string> = { timeout: '演出达到时间上限，已结束并恢复桌面', heartbeat_lost: '与主程序连接中断，已结束并恢复桌面', media_stalled: '视频播放停顿，已结束并恢复桌面', desktop_switched: '检测到桌面切换，已结束演出', desktop_restarted: 'Windows 桌面已重建，演出已结束', parent_lost: '主程序已退出，演出结束' }
      this.state = errors.length || !normal ? { phase: 'failed', error: errors.join('；') || reasons[reason] || reason, outcome: reason } : { phase: 'idle', outcome: reason }
      this.report(this.state.phase === 'failed' ? 'error' : 'info', this.state.phase === 'failed' ? '触发壁纸异常结束' : '触发壁纸正常结束', { reason, errors })
      this.changed()
    })
    return session.cleanup
  }
}
