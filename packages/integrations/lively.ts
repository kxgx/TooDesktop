import { existsSync } from 'node:fs'
import { readFile, stat, rm, mkdir, writeFile } from 'node:fs/promises'
import { join, resolve, dirname, basename } from 'node:path'
import { randomUUID } from 'node:crypto'
import { AppError } from '../core/store.ts'
import { configureLivelyProfile, inspectLivelyProfile, mountPortableLivelyProfile, repairLivelyEntry, type PortableLivelyProfile } from './lively-profile.ts'
import { isAlive, launchLively, livelyCommand, livelyProcess, shutdownLively, waitLivelyReady } from './lively-process.ts'
import { inspectDotnetDesktopRuntime } from './dotnet-runtime.ts'
import type { WallpaperFit } from '../contracts/index.ts'
import { OutfitPlayer, outfitPlanKey } from './outfit-player.ts'
import { hasLivelyPlayers } from './lively-process.ts'
import { closedOutfitLayout } from './lively-layout.ts'
const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
type BackendReporter = (level: 'info' | 'warn' | 'error', message: string, details?: Record<string, unknown>) => void
export type WallpaperPlan = { layout: 'per' | 'duplicate' | 'span'; fit: WallpaperFit; monitors: number[]; targets: { path: string; monitor?: number }[]; signal?:AbortSignal; group?:{id:string;media:{path:string;kind:'image'|'video'}[];geometry:unknown[]} }
export interface WallpaperBackend { ensure(): Promise<void>; close(): Promise<void>; apply(plan: WallpaperPlan): Promise<void>; isPrepared?(plan:WallpaperPlan):Promise<boolean>; stop(): Promise<void>; settings(paused: boolean, volume: number): Promise<void> }
/** One saved Lively layout record: which screen (device) shows which wallpaper project. */
function layoutRecordKey(row: unknown) {
  const item = row as { LivelyScreen?: { DeviceName?: string; DeviceId?: string }; LivelyInfoPath?: string } | null
  return `${item?.LivelyScreen?.DeviceId ?? ''}|${item?.LivelyScreen?.DeviceName ?? ''}|${item?.LivelyInfoPath ?? ''}`.toLowerCase()
}
export class LivelyBackend implements WallpaperBackend {
  private pid?: number
  private starting?: Promise<void>
  private closing = false
  private portableProfile?: PortableLivelyProfile
  private outfit?:OutfitPlayer
  private outfitProjects:{path:string;root:string}[]=[]
  private transport?:{paused:boolean;volume:number}
  constructor(public executable: string, private evidenceDir: string, private profileDir = join(process.env.LOCALAPPDATA || '', 'Lively Wallpaper'), private portableProfileDir?: string, private report: BackendReporter = () => {}, private dotnetRoot?: string) {}
  async ensure() {
    if (this.closing) throw new AppError('closing', '壁纸引擎正在退出')
    if (!existsSync(this.executable)) { this.report('error', '找不到壁纸引擎程序', { executable: this.executable }); throw new AppError('backend_unavailable', '找不到 Lively 壁纸引擎，请先运行环境安装') }
    if (this.dotnetRoot) {
      const runtime = inspectDotnetDesktopRuntime(this.dotnetRoot)
      if (!runtime.ready) {
        this.report('error', '内置 .NET 桌面运行时不完整', { runtime })
        throw new AppError('backend_unavailable', '内置壁纸运行环境不完整，请重新下载完整的 TooDesktop 免安装包')
      }
    }
    if (this.starting) return this.starting
    if (isAlive(this.pid)) return
    const runtime = this.dotnetRoot ? inspectDotnetDesktopRuntime(this.dotnetRoot) : undefined
    this.report('info', '开始连接壁纸引擎', { knownPid: this.pid, portable: Boolean(this.portableProfileDir), runtime: runtime && { bundled: true, hostVersion: runtime.hostVersion, coreVersion: runtime.coreVersion, desktopVersion: runtime.desktopVersion } })
    this.starting = this.start().finally(() => { this.starting = undefined })
    return this.starting
  }
  private async start() {
    let stage = 'find-process', pid: number | undefined
    try {
      pid = await livelyProcess(this.executable)
      stage = 'repair-profile'
      if (!this.portableProfile) { const repaired = await repairLivelyEntry(this.profileDir); if (repaired.length) this.report('info', '已修复上次异常退出留下的壁纸引擎入口', { repaired }) }
      stage = 'mount-profile'
      if (this.portableProfileDir && !this.portableProfile) this.portableProfile = await mountPortableLivelyProfile(this.profileDir, this.portableProfileDir)
      const profileDir = this.portableProfile?.profileDir || this.profileDir
      const portable = Boolean(this.portableProfile)
      if (this.portableProfile) this.report('info', '便携壁纸引擎配置已挂载', { heldStandalone: this.portableProfile.heldStandalone, profileDir })
      this.report('info', pid ? '发现已运行的壁纸引擎' : '没有发现已运行的壁纸引擎', { pid, portable, profileDir })
      stage = 'inspect-profile'; const profile = await inspectLivelyProfile(profileDir, this.executable, portable)
      if (profile.needsUpdate) {
        this.report('info', '正在配置壁纸引擎的后台模式', { pid })
        if (pid) { stage = 'shutdown-for-profile'; await shutdownLively(this.executable, pid, this.dotnetRoot); pid = undefined }
        stage = 'configure-profile'; await configureLivelyProfile(profileDir, this.executable, portable)
      }
      stage = 'launch'; this.pid = pid ?? (await launchLively(this.executable, this.dotnetRoot)).pid!
      this.report('info', pid ? '复用壁纸引擎进程' : '壁纸引擎进程已启动', { pid: this.pid })
      stage = 'wait-grpc'
      await waitLivelyReady(this.pid)
      stage = 'hide-ui'; await this.command(['app', '--showApp', 'false', '--startup', 'false'])
      this.report('info', '壁纸引擎接口已就绪', { pid: this.pid })
    } catch (error) {
      this.report('error', '壁纸引擎启动失败', { stage, pid: this.pid ?? pid, processAlive: isAlive(this.pid ?? pid), error })
      if (!pid && isAlive(this.pid)) process.kill(this.pid!)
      this.pid = undefined
      throw error
    }
  }
  private async command(args: string[]) {
    await livelyCommand(this.executable, args, this.dotnetRoot)
  }
  /**
   * Wait until every player is closed. Returns the records Lively still keeps after that: wallpapers of screens
   * that are no longer connected (Lively queues them to restore if the screen comes back, e.g. the same monitor
   * under an older device name after a reboot). They are not part of any new layout.
   */
  private async waitForEmptyLayout(): Promise<Set<string>> {
    const profileDir = this.portableProfile?.profileDir || this.profileDir, layoutPath = join(profileDir, 'WallpaperLayout.json')
    for (let attempt = 0; attempt < 30; attempt++) {
      const empty = await readFile(layoutPath, 'utf8').then(value => { const layout = JSON.parse(value); return Array.isArray(layout) && layout.length === 0 }).catch(() => true)
      if (empty) return new Set()
      await delay(100)
    }
    try{
      const layout=JSON.parse(await readFile(layoutPath,'utf8')),settings=JSON.parse(await readFile(join(profileDir,'Settings.json'),'utf8'))
      const library=typeof settings.WallpaperDir==='string'?settings.WallpaperDir:join(profileDir,'Library')
      if(closedOutfitLayout(layout,library,await hasLivelyPlayers(this.executable))){
        this.report('info','已确认旧装扮仅剩失效的保存记录',{records:layout.length});return new Set(layout.map(layoutRecordKey))
      }
    }catch(error){this.report('warn','旧装扮记录核对未完成',{error})}
    throw new AppError('backend_unavailable', '旧壁纸未能及时关闭，未应用新的显示布局')
  }
  private async waitForPerLayout(expected: number[], leftovers: Set<string>) {
    const profileDir = this.portableProfile?.profileDir || this.profileDir, layoutPath = join(profileDir, 'WallpaperLayout.json'), wanted = [...new Set(expected)].sort((a, b) => a - b).join(',')
    let actual = ''
    // Lively writes the layout once the page has loaded on that screen: about 2–3 s per screen on a busy PC.
    for (let attempt = 0; attempt < 100; attempt++) {
      actual = await readFile(layoutPath, 'utf8').then(value => {
        const layout = JSON.parse(value) as { LivelyScreen?: { Index?: number } }[]
        return Array.isArray(layout) ? [...new Set(layout.filter(item => !leftovers.has(layoutRecordKey(item))).map(item => item.LivelyScreen?.Index).filter((index): index is number => Number.isInteger(index)))].sort((a, b) => a - b).join(',') : ''
      }).catch(() => '')
      if (actual === wanted) return
      await delay(100)
    }
    this.report('error', '壁纸目标屏幕切换未确认', { wanted, actual, leftovers: leftovers.size })
    throw new AppError('backend_unavailable', '壁纸目标屏幕未能完成切换，当前选择尚未保存')
  }
  async isPrepared(plan:WallpaperPlan){return Boolean(plan.group&&isAlive(this.pid)&&this.outfit?.ready()&&this.outfit.key===await outfitPlanKey(plan))}
  inspectOutfit(){return this.outfit?.inspect()}
  private async releaseOutfit(){
    await this.outfit?.close();this.outfit=undefined
    // These exact paths were allocated by this backend under its owned Lively library.
    for(const project of this.outfitProjects){
      const path=resolve(project.path),root=resolve(project.root)
      if(dirname(path).toLowerCase()!==root.toLowerCase()||!/^too-desktop-outfit-[a-f0-9-]{36}$/.test(basename(path)))throw new AppError('backend_conflict','装扮缓存路径不属于当前壁纸引擎，未清理')
      await rm(path,{recursive:true,force:true})
    }
    this.outfitProjects=[]
  }
  private async prepareOutfit(plan:WallpaperPlan){
    const key=await outfitPlanKey(plan);if(!key)return plan
    const player=new OutfitPlayer(key,plan);this.outfit=player;await player.start()
    const profile=this.portableProfile?.profileDir||this.profileDir
    const settings=JSON.parse(await readFile(join(profile,'Settings.json'),'utf8'))
    const library=typeof settings.WallpaperDir==='string'?settings.WallpaperDir:join(profile,'Library')
    const targets=[]
    for(let slot=0;slot<plan.targets.length;slot++){
      const projectRoot=resolve(library,'wallpapers'),directory=join(projectRoot,`too-desktop-outfit-${randomUUID()}`)
      await mkdir(directory,{recursive:true});this.outfitProjects.push({path:directory,root:projectRoot})
      player.allowLocalPage(directory)
      await writeFile(join(directory,'index.html'),player.page(slot))
      await writeFile(join(directory,'LivelyInfo.json'),JSON.stringify({AppVersion:'2.2.1.0',Title:'TooDesktop · 装扮桌面',Desc:'TooDesktop 当前装扮的本地播放器',Author:'TooDesktop',Type:1,FileName:'index.html',Arguments:'--pause-event true',IsAbsolutePath:false}))
      targets.push({...plan.targets[slot],path:directory})
    }
    return {...plan,targets}
  }
  async apply(plan: WallpaperPlan) {
    if(plan.signal?.aborted)throw new AppError('closing','应用正在退出')
    await this.ensure()
    if (!plan.targets.length) throw new AppError('invalid_request', '没有可用的壁纸目标屏幕')
    if(await this.isPrepared(plan)){
      await this.outfit!.select(plan)
      this.report('info','已切换到装扮内准备好的视频',{mediaCount:plan.group!.media.length,targets:plan.targets.length,pid:this.pid})
      return
    }
    this.report('info', '开始请求壁纸画面', { layout: plan.layout, fit: plan.fit, targets: plan.targets.length, monitors: plan.monitors, extensions: [...new Set(plan.targets.map(target => target.path.split('.').at(-1)?.toLowerCase()))], pid: this.pid })
    // Clear every previous player so an old monitor cannot acknowledge the new plan.
    for (const monitor of plan.monitors) await this.command(['closewp', '--monitor', String(monitor)])
    await this.command(['closewp', '--monitor', '-1'])
    const leftovers = await this.waitForEmptyLayout()
    await this.releaseOutfit();this.transport=undefined
    const playerPlan=await this.prepareOutfit(plan)
    await this.command(['app', '--layout', plan.layout])
    for (const target of playerPlan.targets) await this.command(['setwp', '--file', target.path, ...(target.monitor === undefined ? [] : ['--monitor', String(target.monitor)])])
    if (plan.layout === 'per') {
      const targets = plan.targets.map(target => target.monitor!).filter(Number.isInteger)
      for (const monitor of plan.monitors) if (!targets.includes(monitor)) await this.command(['closewp', '--monitor', String(monitor)])
      await this.waitForPerLayout(targets, leftovers)
    }
    const scaler = { center: 0, stretch: 1, contain: 2, cover: 3 }[plan.fit]
    const propertyMonitors = plan.layout === 'span' ? [undefined] : plan.layout === 'duplicate' ? plan.monitors.map(value => value as number | undefined) : plan.targets.map(target => target.monitor)
    if(!plan.group)for (const monitor of propertyMonitors) await this.command(['setprop', ...(monitor === undefined ? [] : ['--monitor', String(monitor)]), '--property', `scaler=${scaler}`])
    if(this.outfit){
      try{await this.outfit.wait(45000,plan.signal)}catch(error){this.report('error','装扮播放器准备失败',{...this.outfit.inspect(),error});throw error}
      this.report('info','整套装扮媒体已准备好',{mediaCount:plan.group!.media.length,players:this.outfit.expected,pid:this.pid})
      const decoded=this.outfit.inspect()
      // The owned player has acknowledged the current version/selection only after
      // decoding every media item and presenting the selected frame on each screen.
      // Lively's optional CLI screenshot may fail on raised Windows desktops even
      // while WebView2 has delivered these authenticated frame receipts.
      if(!isAlive(this.pid)||!decoded.ready||decoded.clients.some(c=>!c.media||c.media.width<=0||c.media.height<=0))throw new AppError('backend_unavailable','装扮播放器未返回已解码画面')
      this.report('info','装扮逐屏画面确认成功',{players:decoded.expected,version:decoded.version,selection:decoded.selection})
      return
    }
    // CLI acceptance alone is insufficient. Request a fresh frame from every active player.
    const verifyMonitors = plan.layout === 'span' ? [undefined] : plan.layout === 'duplicate' ? plan.monitors : plan.targets.map(target => target.monitor)
    const frames = verifyMonitors.map(() => join(this.evidenceDir, `wallpaper-${randomUUID()}.jpg`))
    try {
      for (let attempt = 0; attempt < 12; attempt++) {
        await delay(700)
        for (let index = 0; index < frames.length; index++) await this.command(['screenshot', '--file', frames[index], ...(verifyMonitors[index] === undefined ? [] : ['--monitor', String(verifyMonitors[index])])])
        await delay(150)
        if ((await Promise.all(frames.map(frame => stat(frame).then(s => s.size > 100).catch(() => false)))).every(Boolean)) { this.report('info', '壁纸画面确认成功', { attempt: attempt + 1, pid: this.pid, layout: plan.layout, monitors: verifyMonitors }); return }
      }
      this.report('error', '壁纸引擎未返回画面', { attempts: 12, pid: this.pid, processAlive: isAlive(this.pid), layout: plan.layout, monitors: verifyMonitors })
      throw new AppError('backend_unavailable', '引擎未返回壁纸画面，当前选择尚未保存')
    } finally { await Promise.all(frames.map(frame => rm(frame, { force: true }).catch(() => {}))) }
  }
  async capture(path: string,monitor?:number) { await this.command(['screenshot', '--file', path,...(monitor===undefined?[]:['--monitor',String(monitor)])]) }
  async stop() { if (this.starting) await this.starting; if (isAlive(this.pid)) await this.command(['closewp', '--monitor', '-1']);await this.releaseOutfit();this.transport=undefined }
  async settings(paused: boolean, volume: number) {
    await this.ensure()
    const changed=!this.transport||this.transport.volume!==volume||this.transport.paused!==paused
    // Outfit pages own per-display volume and duplicate-audio suppression. Keep
    // their host at unity gain; applying the same percentage twice squares it.
    if(!this.outfit||!this.transport)await this.command(['app','--volume',String(this.outfit?100:volume)])
    if(!this.outfit||this.transport?.paused!==paused)await this.command(['app','--play',String(!paused)])
    await this.outfit?.settings(paused,volume,changed);this.transport={paused,volume}
  }
  async close() {
    this.closing = true
    await this.outfit?.close()
    this.report('info', '开始关闭壁纸引擎', { pid: this.pid, processAlive: isAlive(this.pid) })
    await this.starting?.catch(() => {})
    let closed = !this.pid
    if(this.outfit&&isAlive(this.pid)){await this.command(['closewp','--monitor','-1']);await this.waitForEmptyLayout()}
    try { if (this.pid) { await shutdownLively(this.executable, this.pid, this.dotnetRoot); closed = true } }
    finally {
      this.pid = undefined
      await this.releaseOutfit()
      if (closed) { await this.portableProfile?.release(); this.portableProfile = undefined }
    }
    this.report('info', '壁纸引擎已关闭', { closed })
  }
}
