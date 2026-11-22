import { DesktopPlayback, type DesktopApplyContext } from './desktop-playback.ts'
import { outfitForItem } from './character-catalog.ts'
import { existsSync } from 'node:fs'
import { AppError, Store } from './store.ts'
import { commandSchema, desktopLayoutSchema, type Command, type H3RuntimeStatus, type Health, type Reply, type Settings, type Snapshot, type WallpaperDisplay } from '../contracts/index.ts'
import type { WallpaperBackend, WallpaperPlan } from '../integrations/lively.ts'
import { NativeClient } from '../integrations/native.ts'
import { EventCoordinator, type OverlayFactory } from '../events/coordinator.ts'
import type { DiagnosticDetails, DiagnosticLevel } from './diagnostics.ts'
import type { GenerationService } from '../generation/service.ts'
import type { MediaEditPort } from './media-edit.ts'
import type { LocalAIService } from '../ai/service.ts'
import type { AgentService } from '../agent/service.ts'
import type { EventPackageService } from '../events/archive.ts'
import type { CharacterLibrary } from './characters.ts'
import type { CharacterCommand } from '../contracts/characters.ts'
import { videoAssetIds } from '../events/video.ts'
import type { DesktopLoadingPort } from './desktop-loading.ts'
import type { MusicMode } from './music-mode.ts'
import type {RpsGame} from './rps-game.ts'

export interface DiagnosticPort {
  record(level: DiagnosticLevel, scope: string, message: string, details?: DiagnosticDetails): void
  copy(snapshot: Snapshot): Promise<unknown>
  open(): Promise<unknown>
}
const noDiagnostics: DiagnosticPort = { record() {}, async copy() {}, async open() {} }
const fallbackDisplay: WallpaperDisplay = { id: 'primary', index: 1, name: '主显示器', primary: true, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }
const missingH3: H3RuntimeStatus = { status: 'missing', label: '未安装 H3 生成包', detail: '画布项目可以先编辑和保存。', endpoint: 'http://127.0.0.1:8189', packages: [] }

export class Application {
  rps?:RpsGame
  music?:MusicMode
  /** The user's characters (图零零 is built in). */
  characters?:CharacterLibrary
  assistant?: AgentService
  eventPackages?: EventPackageService
  events: EventCoordinator
  apiPort: number | null = null
  wallpaperStatus = '尚未应用壁纸'
  health: Health[]
  desktop: DesktopPlayback
  private closing = false
  private rotation?: NodeJS.Timeout
  private loading?: DesktopLoadingPort
  private loadingAbort = new AbortController()
  private appliedDisplays: WallpaperDisplay[] = []
  setDesktopLoading(loading: DesktopLoadingPort) { this.loading = loading; this.events.loading = loading }
  constructor(public store: Store, private backend: WallpaperBackend, private nativePath: string, livelyPath: string, overlays: OverlayFactory, private changed: () => void, private importMedia: (purpose?: 'wallpaper' | 'generation', paths?: string[]) => Promise<unknown>, private openData: () => Promise<unknown>, lockDesktop = true, private diagnostics: DiagnosticPort = noDiagnostics, private displayProvider: () => WallpaperDisplay[] = () => [fallbackDisplay], public generation?: GenerationService, private mediaEdit?: MediaEditPort, public ai?: LocalAIService) {
    this.events = new EventCoordinator(nativePath, overlays, changed, lockDesktop, undefined, (level, message, details) => diagnostics.record(level, 'event', message, details))
    this.health = [{ id: 'native', label: '桌面交互', status: 'missing', detail: '正在检测' }, { id: 'lively', label: '壁纸引擎', status: existsSync(livelyPath) ? 'ready' : 'missing', detail: existsSync(livelyPath) ? '已安装，应用壁纸时检查画面' : '未安装' }]
    const native = new NativeClient(nativePath)
    native.on('fault', () => {})
    void native.open().then(() => native.request('probe')).then(() => { this.health[0] = { id: 'native', label: '桌面交互', status: 'ready', detail: '原生运行器已连接' }; diagnostics.record('info', 'native', '原生运行器探测成功') }).catch(error => { this.health[0] = { id: 'native', label: '桌面交互', status: 'error', detail: String(error) }; diagnostics.record('error', 'native', '原生运行器探测失败', { error }) }).finally(() => { native.close(); changed() })
    this.desktop = new DesktopPlayback(store, this.events, (s,context)=>this.applySettings(s,context), ()=>backend.stop(), s=>backend.settings(s.paused,s.volume), ()=>this.displays(), changed, text=>{this.wallpaperStatus=text;if(text.endsWith('已启用'))this.health=this.health.filter(h=>h.id!=='desktop-playlist');changed()}, error=>{diagnostics.record('error','desktop-playlist','播放列表已停止',{error});this.wallpaperStatus=String(error);this.health=this.health.filter(h=>h.id!=='desktop-playlist');this.health.push({id:'desktop-playlist',label:'桌面播放列表',status:'error',detail:String(error)});changed()})
    this.rotation = setInterval(() => { void this.desktop.tick().catch(error=>diagnostics.record('error','desktop-playlist','播放调度失败',{error})) }, 1000)
  }
  private displays() {
    const displays = this.displayProvider().filter(display => display.index > 0)
    return displays.length ? displays : [fallbackDisplay]
  }
  snapshot(): Snapshot {
    const generation = this.generation?.snapshot()
    return { characters:this.characters?.snapshot(), rps:this.rps?.snapshot(), music:this.music?.snapshot(), desktop: this.desktop.snapshot(), assets: this.store.assets(), drafts: this.store.drafts(), published: this.store.published(), settings: this.store.settings(), displays: this.displays(), event: this.events.state, eventPackage: this.eventPackages?.state, health: this.health, wallpaperStatus: this.wallpaperStatus, apiPort: this.apiPort, generationProjects: generation?.projects || [], generationJobs: generation?.jobs || [], generationAttention: generation?.attention, h3Runtime: generation?.runtime || missingH3, localAI: this.ai?.snapshot(), localAIModels: this.ai ? [this.ai.snapshot(), ...(this.ai.flashNext ? [this.ai.flashNext.snapshot(), ...(this.ai.qwenIq4 ? [this.ai.qwenIq4.snapshot()] : [])] : [])] : undefined }
  }
  private targetDisplay(settings: Settings) {
    const displays = this.displays()
    return displays.find(display => display.id === settings.wallpaperDisplayId) || displays.find(display => display.primary) || displays[0]
  }
  private wallpaperPlan(settings: Settings): WallpaperPlan {
    const displays = this.displays(), monitors = displays.map(display => display.index)
    if (settings.wallpaperLayout === 'duplicate' || settings.wallpaperLayout === 'span') {
      if (!settings.wallpaperId) return { layout: settings.wallpaperLayout, fit: settings.wallpaperFit, monitors, targets: [] }
      return { layout: settings.wallpaperLayout, fit: settings.wallpaperFit, monitors, targets: [{ path: this.store.assetPath(settings.wallpaperId) }] }
    }
    if (settings.wallpaperLayout === 'per-display') {
      const connected = new Map(displays.map(display => [display.id, display]))
      const targets = settings.wallpaperAssignments.flatMap(assignment => {
        const display = connected.get(assignment.displayId)
        return display ? [{ path: this.store.assetPath(assignment.assetId), monitor: display.index }] : []
      })
      if (!targets.length && settings.wallpaperId) targets.push({ path: this.store.assetPath(settings.wallpaperId), monitor: this.targetDisplay(settings).index })
      return { layout: 'per', fit: settings.wallpaperFit, monitors: targets.map(target => target.monitor!), targets }
    }
    if (!settings.wallpaperId) return { layout: 'per', fit: settings.wallpaperFit, monitors: [], targets: [] }
    const display = this.targetDisplay(settings)
    return { layout: 'per', fit: settings.wallpaperFit, monitors, targets: [{ path: this.store.assetPath(settings.wallpaperId), monitor: display.index }] }
  }
  private outfitPlan(settings:Settings,context?:DesktopApplyContext):WallpaperPlan {
    const plan=this.wallpaperPlan(settings)
    if(context?.mode!=='tuling'||!plan.targets.length)return plan
    const published=this.store.published(),assets=this.store.assets()
    const assigned=settings.wallpaperLayout==='per-display'?settings.wallpaperAssignments.filter(a=>this.displays().some(d=>d.id===a.displayId)).map(a=>a.assetId):[]
    const targetIds=assigned.length?assigned:settings.wallpaperId?[settings.wallpaperId]:[]
    const outfits=[...new Set(targetIds.map(id=>outfitForItem(context.state,{kind:'asset',id},published)).filter((id):id is string=>Boolean(id)))].sort()
    if(!outfits.length)return plan
    const media=assets.filter(a=>a.kind!=='audio'&&(targetIds.includes(a.id)||outfits.includes(outfitForItem(context.state,{kind:'asset',id:a.id},published)||''))).map(a=>({path:this.store.assetPath(a.id),kind:a.kind as 'image'|'video'}))
    return {...plan,group:{id:outfits.join('|'),media,geometry:this.displays().map(d=>({index:d.index,bounds:d.bounds,scaleFactor:d.scaleFactor}))}}
  }
  private async applySettings(settings: Settings, context?:DesktopApplyContext) {
    const plan = this.outfitPlan(settings,context)
    if (!plan.targets.length) { await this.backend.stop(); this.appliedDisplays = []; return }
    const displays = this.planDisplays(plan)
    const covered = [...new Map([...this.appliedDisplays, ...displays].map(d => [d.id, d])).values()]
    const prepared=plan.group&&await this.backend.isPrepared?.(plan)
    const release = prepared ? undefined : await this.loading?.begin(covered, this.loadingAbort.signal)
    try {
      if (this.closing) return
      await this.backend.apply({...plan,signal:this.loadingAbort.signal})
      await this.backend.settings(settings.paused, settings.volume)
      this.appliedDisplays = displays
      this.health[1] = {id:'lively',label:'壁纸引擎',status:'ready',detail:'后台引擎已连接'}
    } finally { release?.() }
  }
  private planDisplays(plan: WallpaperPlan) {
    if (!plan.targets.length) return []
    return this.displays().filter(d => plan.targets.some(t => t.monitor === undefined || t.monitor === d.index))
  }
  private activeLabel(settings: Settings) {
    const count = this.wallpaperPlan(settings).targets.length
    return settings.paused ? '壁纸已暂停' : settings.wallpaperLayout === 'per-display' && count > 1 ? `${count} 个屏幕的壁纸已启用` : '壁纸已启用'
  }
  async start() {
    this.diagnostics.record('info', 'application', '开始初始化后台组件')
    let release: (() => void) | undefined
    try {
      const desktop = this.desktop.snapshot()
      const displays = desktop.activeMode ? this.planDisplays(this.wallpaperPlan(desktop.profiles[desktop.activeMode].settings)) : []
      if (displays.length) release = await this.loading?.begin(displays, this.loadingAbort.signal)
      if (this.closing) return
      await this.backend.ensure()
      this.health[1] = { id: 'lively', label: '壁纸引擎', status: 'ready', detail: '后台引擎已连接' }
      this.diagnostics.record('info', 'application', '壁纸引擎连接成功')
      if (!this.closing) await this.restoreWallpaper()
    } catch (error) {
      this.health[1] = { id: 'lively', label: '壁纸引擎', status: 'error', detail: String(error) }
      this.wallpaperStatus = error instanceof Error ? error.message : String(error)
      this.diagnostics.record('error', 'application', '后台组件初始化失败', { error })
    } finally { release?.(); this.changed() }
  }
  async restoreWallpaper() { await this.desktop.restore(); this.changed() }
  async request(input: unknown): Promise<Reply> {
    if (this.closing) return { ok: false, code: 'closing', error: '应用正在退出' }
    let commandType = input && typeof input === 'object' && 'type' in input ? String(input.type) : 'unknown'
    try { const command = commandSchema.parse(input); commandType = command.type; const data = await this.execute(command); this.changed(); return { ok: true, data } }
    catch (error) {
      const code = error instanceof AppError ? error.code : 'invalid_request'
      this.diagnostics.record(code === 'busy' ? 'warn' : 'error', 'command', '操作执行失败', { command: commandType, code, error })
      this.changed(); return { ok: false, code, error: error instanceof Error ? error.message : String(error) }
    }
  }
  private async execute(command: Command): Promise<unknown> {
    if(command.type==='desktop.interaction.status')return {...this.desktop.interaction(),music:this.music?.snapshot(),rps:this.rps?.snapshot()}
    if(command.type.startsWith('rps.')){
      if(!this.rps)throw new AppError('rps_unavailable','没有可用的猜拳视频（图零零的猜拳素材不随开源版发布）')
      if(command.type==='rps.start'&&this.music?.active)await this.music.stop()
      return this.rps.command(command as Extract<Command,{type:`rps.${string}`}> )
    }
    if(this.rps?.active&&(command.type==='event.cancel'||command.type==='music.start'||['desktop.play','desktop.stop','desktop.next','desktop.outfit.apply','desktop.configure','desktop.settings','desktop.interaction.trigger','desktop.interaction.idle','event.trigger','wallpaper.set','wallpaper.stop','wallpaper.settings'].includes(command.type)))await this.rps.stop()
    if(command.type.startsWith('music.')){
      if(!this.music)throw new AppError('music_unavailable','音乐模式尚未就绪')
      if(command.type==='music.status')return this.music.snapshot()
      if(command.type==='music.start')return this.music.start(command.outfitId)
      if(command.type==='music.stop')return this.music.stop()
      if(command.type==='music.dismiss')return this.music.dismiss()
      if(command.type==='music.settings')return this.music.settings(command.enabled)
      if(command.type==='music.assign')return this.music.assign(command.outfitId,command.assetId)
    }
    if(this.music?.active&&(command.type==='event.cancel'||['desktop.play','desktop.stop','desktop.next','desktop.outfit.apply','desktop.configure','desktop.settings','desktop.interaction.trigger','desktop.interaction.idle','event.trigger','wallpaper.set','wallpaper.stop','wallpaper.settings'].includes(command.type)))await this.music.stop()
    if (command.type.startsWith('assistant.')) {
      if (!this.assistant) throw new AppError('assistant_unavailable', '本地助手尚未就绪')
      return this.assistant.command(command as Extract<Command, { type: `assistant.${string}` }>)
    }
    if(command.type.startsWith('character.')){if(!this.characters)throw new AppError('unavailable','角色功能尚未就绪');return this.characters.command(command as CharacterCommand)}
    if(command.type.startsWith('desktop.') && command.type!=='desktop.layout')return this.desktop.command(command as Extract<Command,{type:`desktop.${string}`}> )
    switch (command.type) {
      case 'snapshot': return this.snapshot()
      case 'desktop.layout': {
        if (this.events.busy) throw new AppError('busy', '请在演出结束后刷新桌面布局')
        const native = new NativeClient(this.nativePath); native.on('fault', () => {})
        try { await native.open(); return desktopLayoutSchema.parse(await native.request('desktop-layout')) } finally { native.close() }
      }
      case 'assets.import': return this.importMedia(command.purpose, command.paths)
      case 'assets.usage': return this.store.assetUsage(command.id)
      case 'assets.delete': {
        const users = this.characters?.usedBy(command.id) ?? []
        if (users.length) throw new AppError('asset_in_use', `角色“${users[0]}”正在使用这个素材，请先在角色页更换`)
        await this.store.deleteAsset(command.id); this.changed(); return
      }
      case 'assets.derive': {
        if (!this.mediaEdit) throw new AppError('media_unavailable', '媒体编辑器不可用')
        return this.mediaEdit.derive(command.edit)
      }
      case 'assets.derive.cancel': return this.mediaEdit?.cancel(command.id)
      case 'app.open-data': return this.openData()
      case 'app.copy-diagnostics': return this.diagnostics.copy(this.snapshot())
      case 'app.open-logs': return this.diagnostics.open()
      case 'draft.save': this.store.saveDraft(command.spec); return command.spec
      case 'draft.delete': this.store.deleteDraft(command.id); return
      case 'event.package.export':
      case 'event.package.import':
      case 'event.package.cancel': {
        if (!this.eventPackages) throw new AppError('package_unavailable', '作品包功能尚未就绪')
        if (command.type === 'event.package.cancel') return this.eventPackages.cancel()
        return command.type === 'event.package.import' ? this.eventPackages.import() : this.eventPackages.export(command.source, command.id)
      }
      case 'event.publish': return this.store.publish(command.spec)
      case 'event.cancel': await this.events.cancel();this.desktop.settleEvents();return
      case 'generation.project.save': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.save(command.project)
      }
      case 'generation.project.delete': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.delete(command.id)
      }
      case 'generation.runtime.probe': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.probe()
      }
      case 'generation.setup.install': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.install(command.profileId, command.acceptedLicense)
      }
      case 'generation.setup.cancel': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.cancelInstall()
      }
      case 'generation.license.open': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.openLicense()
      }
      case 'generation.package.activate': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.activate(command.packageId)
      }
      case 'generation.start': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.submit(command.project, command.nodeId)
      }
      case 'generation.cancel': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.cancel(command.jobId)
      }
      case 'generation.continue-waiting': {
        if (!this.generation) throw new AppError('h3_unavailable', '当前版本没有启用 H3 创作模块')
        return this.generation.continueWaiting(command.jobId, command.detectedAt)
      }
      case 'ai.runtime.probe': { if(!this.ai)throw new AppError('ai_unavailable','本地 AI 服务未启用'); return this.ai.probe(command.modelId) }
      case 'ai.setup.install': { if(!this.ai)throw new AppError('ai_unavailable','本地 AI 服务未启用'); return this.ai.install(command.modelId) }
      case 'ai.setup.cancel': { if(!this.ai)throw new AppError('ai_unavailable','本地 AI 服务未启用'); return this.ai.cancelInstall(command.modelId) }
      case 'event.trigger': {
        const revision=this.store.revision(command.revisionId)
        return this.desktop.play('tuling',{kind:'event',id:revision.spec.id},false,revision.revisionId)
      }
      case 'wallpaper.apply': return this.desktop.play('wallpaper',{kind:'asset',id:command.assetId},false,undefined,command)
      case 'wallpaper.stop': return this.desktop.stop()
      case 'wallpaper.settings': return this.desktop.settings('wallpaper',command.patch)
      default: throw new AppError('invalid_request','不支持的操作')
    }
  }
  async close() {
    this.diagnostics.record('info', 'application', '开始正常退出')
    this.closing = true; this.loadingAbort.abort(); clearInterval(this.rotation); await this.rps?.close(); await this.music?.close(); await this.assistant?.close()
    await this.desktop.close(); await this.events.cancel()
    try { await this.eventPackages?.close(); await this.mediaEdit?.close(); await this.generation?.close(); await this.ai?.close(); await this.backend.close() } finally { this.store.close(); this.diagnostics.record('info', 'application', '应用数据已安全关闭') }
  }
}
