import { captureTaskbars } from './taskbar-preview.ts'
import {Companion,companionPersona,orbPersona} from '../../../packages/core/companion.ts'
import { CharacterLibrary } from '../../../packages/core/characters.ts'
import { companionCompaction } from '../../../packages/core/character-prompt.ts'
import { characterVideoProject } from '../../../packages/generation/character-project.ts'
import { wardrobeOutfits } from '../../../packages/core/character-catalog.ts'
import type { ChatCharacter } from '../../../packages/core/tuling-chat.ts'
import {LocalVoice} from '../../../packages/ai/voice.ts'
import {TooVoiceEngine} from '../../../packages/ai/too-voice.ts'
import {SmallChatModel} from '../../../packages/ai/small-llm.ts'
import {VoiceClone} from '../../../packages/ai/voice-clone.ts'
import {detectHardware} from '../../../packages/ai/hardware.ts'
import {setCoreCommand} from '../../../packages/ai/core-bridge.ts'
import {TulingChat} from '../../../packages/core/tuling-chat.ts'
import {tulingCommand} from '../../../packages/contracts/tuling.ts'
import {GameLauncher,installedSteamGames} from '../../../packages/core/game-launcher.ts'
import {companionCommand,companionOrbCommands} from '../../../packages/contracts/companion.ts'
import { desktopLayoutSchema, interactionUiSchema } from '../../../packages/contracts/index.ts'
import { InteractionLauncher } from './interaction-launcher.ts'
import { DesktopLoadingController } from './desktop-loading.ts'
import { runDesktopLoadingCheck } from './desktop-loading-check.ts'
import { interactionRequestTypes } from '../../../packages/core/desktop-interaction.ts'
import {RpsGame,loadRpsCatalog} from '../../../packages/core/rps-game.ts'
import {rpsSurfaceRequests} from '../../../packages/contracts/rps.ts'
import {rpsControlsBounds,rpsControlsShape} from '../../../packages/core/rps-layout.ts'
import {rpsMediaFile,rpsMediaHandler} from './rps-media.ts'
import { DesktopHost, RemoteWindow, type ResolvedMedia } from './desktop-host-client.ts'
import { runDesktopHost } from './desktop-host.ts'
import { desktopHostFlag } from './desktop-host-wire.ts'
import { runInteractionCheck } from './interaction-check.ts'
import { app, BrowserWindow, ipcMain, protocol, nativeImage, dialog, Tray, Menu, screen, shell, clipboard, Notification, safeStorage, net, session } from 'electron'
import { ModelRouter } from '../../../packages/ai/model-router.ts'
import { prepareAssistantImage } from './assistant-image.ts'
import { importablePicture, pictureError, pictureExtensions, readPicture } from './image-decode.ts'
/** What the local picture model offers studio.image. */
type LocalImageService={status():Promise<{ready:boolean;note?:string;canDownload?:boolean}>;generate(input:{prompt:string;aspectRatio:string;resolution:'1K'|'2K'|'4K';transparent?:boolean;references:string[];signal:AbortSignal;progress?(fraction:number):void}):Promise<string>}
import { basename, join, dirname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { copyFileSync, createReadStream, mkdirSync, existsSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { Readable } from 'node:stream'
import type { Server } from 'node:http'
import { randomUUID } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { AppError, Store, type MediaInfo } from '../../../packages/core/store.ts'
import { Application } from '../../../packages/core/application.ts'
import { startApi } from '../../../packages/core/api.ts'
import { LivelyBackend } from '../../../packages/integrations/lively.ts'
import type { SurfacePayload } from '../../../packages/contracts/index.ts'
import { MusicMode } from '../../../packages/core/music-mode.ts'
import type { OverlayFactory } from '../../../packages/events/coordinator.ts'
import { runSmoke } from './smoke.ts'
import { runVisualCheck } from './visual-check.ts'
import { runEditorCheck } from './editor-check.ts'
import { runVideoCheck } from './video-check.ts'
import { EventPackageService } from '../../../packages/events/archive.ts'
import { builtinMediaPresent, ensureBuiltinEvents } from '../../../packages/events/builtin.ts'
import { runDesktopCheck } from './desktop-check.ts'
import { checkBuiltinEvents } from './builtin-events-check.ts'
import { runIconPerformanceCheck } from './icon-performance-check.ts'
import { DiagnosticLog } from '../../../packages/core/diagnostics.ts'
import { ComfyUIGenerationBackend } from '../../../packages/integrations/comfyui-generation.ts'
import { LocalModelRuntime } from '../../../packages/integrations/local-model.ts'
import { LocalAIService } from '../../../packages/ai/service.ts'
import { AssistantBrowser } from './assistant-browser.ts'
import { AgentService } from '../../../packages/agent/service.ts'
import { SharedModelStructured } from '../../../packages/ai/shared-structured.ts'
import { runAssistantCheck } from './assistant-check.ts'
import { InferenceResources } from '../../../packages/ai/resources.ts'
import { LocalImage } from '../../../packages/ai/local-image.ts'
import { H3IntentPreparer } from '../../../packages/generation/preparation.ts'
import { ScheduledGenerationBackend } from '../../../packages/generation/scheduled-backend.ts'
import { createReferenceReader } from './reference-reader.ts'
import { GenerationService } from '../../../packages/generation/service.ts'
import type { Asset } from '../../../packages/contracts/index.ts'
import { runGenerationCheck } from './generation-check.ts'
import { runStudioReview } from './studio-review.ts'
import { createMediaEditor } from './media-edit.ts'
import { H3RuntimeInstaller } from '../../../packages/generation/runtime-installer.ts'
import { H3ModelRepository } from '../../../packages/generation/model-repository.ts'
import { H3SetupManager } from '../../../packages/generation/setup.ts'
import h3RuntimeCatalog from '../../../config/h3-runtime.json' with { type: 'json' }
import h3ModelCatalog from '../../../config/h3-models.json' with { type: 'json' }
const here = dirname(fileURLToPath(import.meta.url)), developmentRoot = join(here, '../..')
// Chromium 沙箱在 SMB/网络盘上无法启动子进程（GPU/渲染进程 launch-failed，随后 FATAL 退出，窗口都来不及创建）。
// 必须在启动最早期识别网络路径（UNC 前缀或映射网络盘）并对本次进程禁用沙箱；本地盘环境不受影响。
function onNetworkPath(target: string) {
  if (target.startsWith('\\\\')) return true
  const drive = /^([A-Za-z]:)/.exec(target)?.[1]
  if (!drive) return false
  // 用户映射的网络盘在注册表 HKCU\Network\<盘符> 下登记，键名恒为 ASCII（不受系统语言/代码页影响），
  // 探测约 30ms；不可用系统工具的本地化输出判断（中文 Windows 下会被误解码）。
  try { return /HKEY_/i.test(String(execFileSync('reg', ['query', `HKCU\\Network\\${drive[0]}`], { windowsHide: true, timeout: 1500 }))) } catch { return false }
}
// 每进程只判定一次；打包模式 exe 与应用同盘，只查 exe 路径。已有 --no-sandbox 时不探测不重复。
const networkDisk = process.argv.includes('--no-sandbox') ? false : onNetworkPath(process.execPath) || (!app.isPackaged && onNetworkPath(here))
if (networkDisk) app.commandLine.appendSwitch('no-sandbox')
app.setName('TooDesktop'); app.setAppUserModelId('app.toodesktop.windows')
// The separate process that owns every desktop-layer window (docs/contracts/desktop-host-v1.md).
const hostMode = process.argv.includes(desktopHostFlag)
const studioReview = process.argv.includes('--studio-review') && !app.isPackaged
const assistantCheck = process.argv.includes('--assistant-check') && !app.isPackaged
const desktopCheck = process.argv.includes('--desktop-check') && !app.isPackaged
const builtinCheck = process.argv.includes('--builtin-events-check') && !app.isPackaged
const videoCheck = process.argv.includes('--video-check') && !app.isPackaged
const visualCheck = process.argv.includes('--visual-check'), editorCheck = process.argv.includes('--editor-check'), generationCheck = process.argv.includes('--generation-check'), iconPerformanceCheck = process.argv.includes('--icon-performance-check'), smoke = process.argv.includes('--smoke') || visualCheck || editorCheck || generationCheck || iconPerformanceCheck || studioReview || assistantCheck || videoCheck || builtinCheck || desktopCheck
const appDir = app.isPackaged ? dirname(process.execPath) : developmentRoot
const resourceRoot = app.isPackaged ? process.resourcesPath : developmentRoot
setCoreCommand(app.isPackaged?join(resourceRoot,'too-core','too-core.exe'):join(resourceRoot,'native/too-core/target/release/too-core.exe'))
const dataDir = process.env.TOO_DATA_DIR || (app.isPackaged ? join(appDir, 'data') : join(developmentRoot, '.data', smoke ? `smoke-${Date.now()}` : 'app'))
mkdirSync(dataDir, { recursive: true }); app.setPath('userData', join(dataDir, hostMode ? 'electron-desktop-host' : 'electron'))
// Everything TooDesktop writes stays in its own folder: temp files of the app and of every helper it starts (voice
// engine, model servers, wallpaper engine, ComfyUI) go to data	mp, emptied at each start (after the instance lock).
const tempDir = join(dataDir, 'tmp'); mkdirSync(tempDir, { recursive: true })
process.env.TEMP = process.env.TMP = tempDir
try { app.setPath('temp', tempDir) } catch { /* the env vars still cover the helpers */ }
const systemLivelyProfile = join(process.env.LOCALAPPDATA || '', 'Lively Wallpaper')
const diagnostics = new DiagnosticLog(dataDir, app.getVersion(), app.isPackaged ? join(dataDir, 'lively') : systemLivelyProfile, [appDir, resourceRoot], { rotate: !hostMode })
if (networkDisk) diagnostics.record('warn', 'application', '网络盘路径，已禁用 Chromium 沙箱', { executable: app.isPackaged ? '应用目录' : '开发目录' })
const originalConsoleError = console.error.bind(console), originalConsoleWarn = console.warn.bind(console)
const printable = (value: unknown) => { try { return value && typeof value === 'object' && 'message' in value ? `${'name' in value ? value.name : 'Error'}: ${value.message}\n${'stack' in value ? value.stack || '' : ''}` : typeof value === 'string' ? value : JSON.stringify(value) } catch { return String(value) } }
const resizeObserverNotices = new Set(['ResizeObserver loop completed with undelivered notifications.', 'ResizeObserver loop limit exceeded'])
let resizeObserverNoticeRecorded = false
console.error = (...values) => { diagnostics.record('error', 'console', values.map(printable).join(' ')); originalConsoleError(...values) }
console.warn = (...values) => { diagnostics.record('warn', 'console', values.map(printable).join(' ')); originalConsoleWarn(...values) }
process.on('uncaughtExceptionMonitor', error => diagnostics.exception('process', '未捕获的主进程异常', error))
process.on('unhandledRejection', error => diagnostics.exception('process', '未处理的异步异常', error))
diagnostics.record('info', hostMode ? 'desktop-host' : 'application', hostMode ? '桌面宿主进程启动' : 'TooDesktop 进程启动', { version: app.getVersion(), packaged: app.isPackaged, mode: smoke ? visualCheck ? 'visual-check' : editorCheck ? 'editor-check' : generationCheck ? 'generation-check' : iconPerformanceCheck ? 'icon-performance-check' : 'smoke' : 'normal' })
protocol.registerSchemesAsPrivileged(['too-asset','too-rps','too-voice','too-tuling'].map(scheme=>({scheme,privileges:{standard:true,secure:true,supportFetchAPI:true,corsEnabled:true,stream:true}})))
const surfaces = new Map<number, SurfacePayload>(), mediaHandlers = new Map<number, (message: any) => void>()
let companion:Companion|undefined, companionVoice:LocalVoice|undefined, tuling:TulingChat|undefined
let main: BrowserWindow, core: Application, tray: Tray, server: Server, launcher:InteractionLauncher|undefined, desktopLoading:DesktopLoadingController|undefined, quitting = false
const webPreferences = { preload: join(here, '../preload/index.cjs'), contextIsolation: true, sandbox: true, nodeIntegration: false, backgroundThrottling: false }
function rendererConsole(surface: string, level: string, message: string, line: number, source: string) {
  if (resizeObserverNotices.has(message)) {
    if (!resizeObserverNoticeRecorded) diagnostics.record('warn', 'renderer', 'Chromium 尺寸观察通知已去重', { surface, message })
    resizeObserverNoticeRecorded = true
    return
  }
  if (level === 'warning' || level === 'error') diagnostics.record(level === 'error' ? 'error' : 'warn', 'renderer', message, { surface, line, source })
}
// Desktop-layer surfaces: windows that are parented into Explorer's desktop. In normal runs they live in the
// desktop host process, so Explorer and this process can never hang or crash each other through them.
let desktopHost: DesktopHost | undefined
function surfaceWindow(options: Electron.BrowserWindowConstructorOptions, payload: SurfacePayload): BrowserWindow {
  if (!desktopHost) return makeWindow(options, payload)
  const win = desktopHost.create(options, payload), id = win.webContents.id
  surfaces.set(id, payload)
  win.webContents.on('render-process-gone', (_event: unknown, details: { reason?: string; exitCode?: number; host?: string }) => diagnostics.record('error', 'renderer', '渲染进程退出', { surface: payload.kind, desktopHost: true, reason: details?.reason, exitCode: details?.exitCode, detail: details?.host }))
  win.once('closed', () => { surfaces.delete(id); mediaHandlers.delete(id) })
  return win as unknown as BrowserWindow
}
/** The process that owns a surface window: Windows checks this before parenting it into the desktop. */
const surfaceOwner = (win: unknown) => win instanceof RemoteWindow ? win.ownerPid : process.pid
// IPC from desktop host pages arrives here with the same validation as local pages (sender id + main frame).
const remoteFrame = {}
const remoteHandlers = new Map<string, (event: any, ...args: any[]) => unknown>(), remoteListeners = new Map<string, (event: any, ...args: any[]) => void>()
function handle(channel: string, handler: (event: Electron.IpcMainInvokeEvent, ...args: any[]) => unknown) { remoteHandlers.set(channel, handler); ipcMain.handle(channel, handler) }
function listen(channel: string, listener: (event: Electron.IpcMainEvent, ...args: any[]) => void) { remoteListeners.set(channel, listener); ipcMain.on(channel, listener) }
const remoteEvent = (id: number) => ({ sender: { id, mainFrame: remoteFrame }, senderFrame: remoteFrame })
let resolveRemoteMedia: (url: string) => ResolvedMedia | undefined = () => undefined
/** The main window's theme choice, passed on to desktop host windows (they cannot see its localStorage). */
let appearance: 'system' | 'light' | 'dark' = 'system'
/**
 * 自愈：Chromium 沙箱在某些环境（网络驱动器、受限安全策略）无法启动子进程，
 * 表现为主窗口渲染进程 launch-failed。检测到时改用无沙箱模式重启一次；
 * 已带 --no-sandbox 的进程不会再次重启，本地磁盘正常环境不受影响。
 */
let sandboxRelaunched = false
function relaunchWithoutSandbox(reason: string) {
  if (sandboxRelaunched || process.argv.includes('--no-sandbox')) return false
  sandboxRelaunched = true
  diagnostics.record('warn', 'application', '沙箱无法启动子进程，改用无沙箱模式重新启动', { reason })
  app.relaunch({ args: [...process.argv.slice(1), '--no-sandbox'] })
  app.exit(0)
  return true
}
function makeWindow(options: Electron.BrowserWindowConstructorOptions, payload: SurfacePayload) {
  const win = new BrowserWindow({ ...options, webPreferences })
  win.webContents.on('console-message', details => rendererConsole(payload.kind, details.level, details.message, details.lineNumber, details.sourceId))
  win.webContents.on('render-process-gone', (_event, details) => {
    diagnostics.record('error', 'renderer', '渲染进程退出', { surface: payload.kind, reason: details.reason, exitCode: details.exitCode })
    if (payload.kind === 'main' && details.reason === 'launch-failed' && !smoke) relaunchWithoutSandbox(`exit ${details.exitCode ?? 'unknown'}`)
  })
  win.on('unresponsive', () => diagnostics.record('warn', 'renderer', '窗口长时间无响应', { surface: payload.kind }))
  win.webContents.on('did-fail-load', (_event, code, description, url, isMainFrame) => { if (isMainFrame) diagnostics.record('error', 'renderer', '页面加载失败', { surface: payload.kind, code, description, url }) })
  surfaces.set(win.webContents.id, payload)
  // Only the model guide's official download pages may open, and only in the user's own browser.
  win.webContents.setWindowOpenHandler(({ url }) => { if (payload.kind === 'main' && /^https:\/\/(?:modelscope\.cn|huggingface\.co|github\.com|cloud\.siliconflow\.cn|platform\.openai\.com)\//.test(url)) void shell.openExternal(url); return { action: 'deny' } })
  win.webContents.on('will-navigate', event => event.preventDefault())
  const id = win.webContents.id
  win.once('closed', () => { surfaces.delete(id); mediaHandlers.delete(id) })
  return win
}
async function load(win: BrowserWindow, query: Record<string, string> = {}) {
  if ((win as unknown) instanceof RemoteWindow) { const remote = win as unknown as RemoteWindow; await remote.load(query); remote.webContents.send('too:event', { type: 'appearance', preference: appearance }); return }
  const editor = process.argv.includes('--editor') && surfaces.get(win.webContents.id)?.kind === 'main'
  const parameters = { ...query, ...(editor ? { editor: 'true' } : {}) }
  if (process.env.ELECTRON_RENDERER_URL) { const url = new URL(process.env.ELECTRON_RENDERER_URL); for (const [key, value] of Object.entries(parameters)) url.searchParams.set(key, value); await win.loadURL(url.toString()) }
  else await win.loadFile(join(here, '../renderer/index.html'), Object.keys(parameters).length ? { query: parameters } : undefined)
}
let attentionKey = '', attentionNotification: Notification | undefined
function changed() {
  if (quitting || !core || !main || main.isDestroyed()) return
  const snapshot = core.snapshot(), attention = snapshot.generationAttention
  main.webContents.send('too:event', { type: 'snapshot', snapshot })
  tuling?.lookChanged()   // R027: the worn outfit's chat look may have changed
  launcher?.sync(snapshot)
  const key = attention ? `${attention.jobId}:${attention.detectedAt}` : ''
  if (key === attentionKey) return
  attentionKey = key; attentionNotification?.close(); attentionNotification = undefined
  if (!attention) { main.flashFrame(false); return }
  if (!smoke && !main.isFocused()) {
    main.flashFrame(true)
    if (Notification.isSupported()) {
      try {
      attentionNotification = new Notification({ title: 'TooDesktop · 视频生成需要确认', body: '生成任务可能停滞。打开 TooDesktop，选择继续等待或取消任务。', silent: true })
      attentionNotification.on('click', () => { if (!main.isDestroyed()) { if (main.isMinimized()) main.restore(); main.show(); main.focus(); main.flashFrame(false) } })
      attentionNotification.on('failed', (_event, error) => diagnostics.record('warn', 'h3', '系统生成提醒未能显示，应用内提示仍保留', { error }))
      attentionNotification.show()
      } catch (error) { diagnostics.record('warn', 'h3', '系统生成提醒未能创建，应用内提示仍保留', { error }) }
    }
  }
}
async function probe(store: Store, id: string, kind: Asset['kind']): Promise<MediaInfo> {
  if (kind === 'image') {
    const image = await readPicture(store.assetPath(id)), size = image.getSize()
    return { ...size, durationMs: null, thumbnail: image.resize({ width: 640 }).toPNG() }
  }
  const win = makeWindow({ show: false, width: 640, height: 360 }, { kind: 'probe', assetId: id, url: `too-asset://media/${id}?probe=${randomUUID()}`, mediaKind: kind })
  return new Promise((resolve, reject) => {
    let done = false
    const finish = (error?: Error, result?: MediaInfo) => { if (done) return; done = true; clearTimeout(timer); win.destroy(); error ? reject(error) : resolve(result!) }
    const timer = setTimeout(() => finish(new Error(`${kind === 'audio' ? '音频' : '视频'}解码超时`)), 15000)
    win.webContents.on('render-process-gone', () => finish(new Error('媒体解码进程异常退出')))
    mediaHandlers.set(win.webContents.id, message => {
      if (message.type === 'error') finish(new Error(message.error || '媒体无法解码'))
      if (message.type === 'probe' && typeof message.thumbnail === 'string' && message.thumbnail.startsWith('data:image/png;base64,') && message.thumbnail.length < 5000000) finish(undefined, { width: message.width, height: message.height, durationMs: message.durationMs, thumbnail: Buffer.from(message.thumbnail.split(',')[1], 'base64') })
    })
    void load(win).catch(error => finish(error))
  })
}
const overlays: OverlayFactory = { async prepare(spec, asset, callbacks, signal, desktop, assets, music, game) {
  signal.throwIfAborted()
  const display=game?screen.getAllDisplays().find(d=>String(d.id)===game.displayId):undefined
  if(game&&!display)throw Error('游戏显示器已断开')
  const bounds = display?display.bounds:screen.getPrimaryDisplay().bounds
  const win = surfaceWindow({ ...bounds, ...(music||game?{thickFrame:false}:{}), show: false, frame: false, transparent: true, hasShadow: false, resizable: false, skipTaskbar: true, focusable: false, alwaysOnTop: false }, game?{kind:'rps-game',game}:{ kind: 'overlay', spec, asset, assets, desktop, music,volume:core?.snapshot().desktop.profiles[core.snapshot().desktop.activeMode||'tuling'].settings.volume??100 })
  win.setIgnoreMouseEvents(!game)
  const controlsBounds=display?rpsControlsBounds(display.workArea,display.scaleFactor):undefined
  const controls=game&&controlsBounds?surfaceWindow({...controlsBounds,backgroundColor:'#00000000',thickFrame:false,show:false,frame:false,transparent:true,hasShadow:false,resizable:false,skipTaskbar:true,focusable:true,alwaysOnTop:false},{kind:'rps-controls',state:game.state}):undefined
  if(controls&&controlsBounds)controls.setShape(rpsControlsShape(controlsBounds.width,controlsBounds.height))
  return new Promise((resolve, reject) => {
    let prepared = false, closed = false,videoReady=false,controlsReady=!controls
    const onDisplaysChanged=()=>fail('显示器已变化，猜拳游戏已退出，请重新开始')
    if(game){screen.on('display-removed',onDisplaysChanged);screen.on('display-metrics-changed',onDisplaysChanged)}
    function destroy(){if(controls&&!controls.isDestroyed())controls.destroy();if(!win.isDestroyed())win.destroy()}
    const timer = setTimeout(() => fail('视频准备超时'), 15000)
    const aborted = () => { if (prepared || closed) return; closed = true; clearTimeout(timer); signal.removeEventListener('abort', aborted); destroy(); reject(new DOMException('演出准备已取消', 'AbortError')) }
    signal.addEventListener('abort', aborted, { once: true })
    function fail(message: string) { clearTimeout(timer); if (closed) return; signal.removeEventListener('abort', aborted); if (prepared) callbacks.error(message); else { closed = true; destroy(); reject(new Error(message)) } }
    function ready(){if(prepared||closed||!videoReady||!controlsReady)return;prepared=true;clearTimeout(timer);signal.removeEventListener('abort',aborted);resolve({handle:Number(win.getNativeWindowHandle().readBigUInt64LE()),ownerPid:surfaceOwner(win),...(game?{desktopRect:screen.dipToScreenRect(null,bounds)}:{}),desktopChildren:controls&&controlsBounds?[{handle:Number(controls.getNativeWindowHandle().readBigUInt64LE()),rect:screen.dipToScreenRect(null,controlsBounds),async show(){controls.setShape(rpsControlsShape(controlsBounds.width,controlsBounds.height));controls.showInactive();await (controls as unknown as {flush?():Promise<void>}).flush?.()}}]:[],async showOnDesktop(){win.showInactive();await (win as unknown as {flush?():Promise<void>}).flush?.()},play(){win.webContents.send('too:play')},musicPulse(pulse){if(!win.isDestroyed())win.webContents.send('too:event',{type:'music-pulse',pulse})},rpsState(state){for(const w of [win,controls])if(w&&!w.isDestroyed())w.webContents.send('too:event',{type:'rps-state',state})},close(){closed=true;clearTimeout(timer);destroy()}})}
    win.webContents.on('render-process-gone', () => fail('播放进程异常退出'))
    win.on('closed', () => {
      screen.off('display-removed',onDisplaysChanged);screen.off('display-metrics-changed',onDisplaysChanged)
      if (closed) return
      closed = true; clearTimeout(timer); signal.removeEventListener('abort', aborted);if(controls&&!controls.isDestroyed())controls.destroy()
      if (prepared) callbacks.error('播放窗口已关闭')
      else reject(new Error('媒体准备期间播放窗口已关闭'))
    })
    mediaHandlers.set(win.webContents.id, message => {
      if (message.type === 'ready' && !prepared) {videoReady=true;ready()}
      else if (message.type === 'progress' && Number.isFinite(message.currentMs)) callbacks.progress(message.currentMs)
      else if (prepared && message.type === 'waiting' && typeof message.waiting === 'boolean') callbacks.waiting?.(message.waiting)
      else if (message.type === 'ended') callbacks.ended()
      else if (message.type === 'error') fail(message.error || '视频播放失败')
    })
    if(controls){controls.on('closed',()=>{if(!closed)fail('游戏操作面板已关闭')});controls.webContents.on('render-process-gone',()=>fail('游戏操作面板异常退出'));mediaHandlers.set(controls.webContents.id,message=>{if(message.type==='ready'){controlsReady=true;ready()}else if(message.type==='error')fail(message.error||'游戏操作面板无法显示')});void load(controls).catch(error=>fail(String(error)))}
    void load(win).catch(error => fail(String(error)))
  })
} }
app.on('window-all-closed', () => {})
if (!hostMode) app.on('before-quit', event => { if (!quitting) { event.preventDefault(); quitting = true; launcher?.dispose(); desktopLoading?.dispose(); desktopHost?.dispose(); attentionNotification?.close(); void (async () => { server?.close(); try { await tuling?.close(); await companion?.close(); await core?.close() } catch (error) { console.error('shutdown_failed', error) } finally { tray?.destroy(); app.exit() } })() } })
if (hostMode) runDesktopHost({ preload: webPreferences.preload, rendererUrl: process.env.ELECTRON_RENDERER_URL, rendererFile: join(here, '../renderer/index.html'), schemes: ['too-asset', 'too-rps', 'too-voice', 'too-tuling'] })
else if (!smoke && !app.requestSingleInstanceLock()) app.quit()
else if (!smoke && process.argv.includes('--quit')) app.quit()
else void app.whenReady().then(async () => {
  // This instance holds the lock: last run's temp files can go (one still in use stays until the next start).
  for (const entry of readdirSync(tempDir)) { try { rmSync(join(tempDir, entry), { recursive: true, force: true }) } catch { /* in use */ } }
  app.on('second-instance', (_, argv) => { if (argv.includes('--quit')) app.quit(); else { main?.show(); main?.focus() } })
  const store = new Store(dataDir)
  const rpsDirectory=app.isPackaged?join(resourceRoot,'rps-game'):join(resourceRoot,'resources/rps-game')
  protocol.handle('too-rps',rpsMediaHandler(rpsDirectory))
  protocol.handle('too-asset', async request => {
    try {
      const url = new URL(request.url), match = /^\/([a-f0-9-]{36})(\/thumb)?$/i.exec(url.pathname)
      if (url.hostname !== 'media' || !match) return new Response('', { status: 404 })
      const path = store.assetPath(match[1], !!match[2]), size = statSync(path).size, extension = path.split('.').at(-1)?.toLowerCase()
      const type = ({ png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', webp: 'image/webp', mp4: 'video/mp4', webm: 'video/webm', mov: 'video/quicktime', wav: 'audio/wav', mp3: 'audio/mpeg', flac: 'audio/flac', m4a: 'audio/mp4', aac: 'audio/aac', ogg: 'audio/ogg' } as Record<string, string>)[extension || ''] || 'application/octet-stream'
      const headers = new Headers({ 'Accept-Ranges': 'bytes', 'Access-Control-Allow-Origin': '*', 'Content-Type': type, 'Cache-Control': 'private, max-age=3600' })
      const range = request.headers.get('range'), parsed = range && /^bytes=(\d+)-(\d*)$/i.exec(range)
      let start = 0, end = Math.max(0, size - 1), status = 200
      if (parsed) {
        start = Number(parsed[1]); end = parsed[2] ? Math.min(end, Number(parsed[2])) : end
        if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start > end || start >= size) return new Response('', { status: 416, headers: { 'Content-Range': `bytes */${size}` } })
        status = 206; headers.set('Content-Range', `bytes ${start}-${end}/${size}`)
      }
      headers.set('Content-Length', String(end - start + 1))
      const body = Readable.toWeb(createReadStream(path, { start, end })) as unknown as BodyInit
      return new Response(body, { status, headers })
    } catch { return new Response('', { status: 404 }) }
  })
  const livelyPath = app.isPackaged ? join(resourceRoot, 'lively/Lively.exe') : join(resourceRoot, '.runtime/lively/Lively.exe')
  const dotnetPath = app.isPackaged ? join(resourceRoot, 'dotnet') : join(resourceRoot, '.runtime/dotnet')
  const nativeTriple=process.arch==='arm64'?'aarch64-pc-windows-gnullvm':'x86_64-pc-windows-gnullvm'
  const agentNode=app.isPackaged?'node/node.exe':process.arch==='arm64'?'.runtime/node-arm64/node.exe':'.runtime/node/node.exe'
  const nativePath = app.isPackaged ? join(resourceRoot, 'native/too-desktop-runtime.exe') : join(resourceRoot, 'native/desktop-runtime/target',nativeTriple,'release/too-desktop-runtime.exe')
  const backend = new LivelyBackend(livelyPath, dataDir, systemLivelyProfile, app.isPackaged ? join(dataDir, 'lively') : undefined, (level, message, details) => diagnostics.record(level, 'lively', message, details), dotnetPath)
  const bundledGenerationPackages = app.isPackaged ? join(resourceRoot, 'generation-packages') : join(resourceRoot, 'resources/generation-packages')
  const generationRoot = join(dataDir, 'generation')
  const inferenceResources = new InferenceResources()
  const aiRoot = join(dataDir, 'ai')
  const modelRuntime = new LocalModelRuntime(developmentRoot, app.isPackaged || smoke ? { runtime: join(aiRoot,'runtime','ollama'),models:join(aiRoot,'models'),profile:join(aiRoot,'profile'),logs:join(aiRoot,'logs') } : undefined)
  // 下载走 too-core；系统代理由 Chromium 解析后代入（保持原先 net.fetch 的系统代理语义）。
  const systemProxy=await session.defaultSession.resolveProxy('https://modelscope.cn').then(list=>{const address=/\bPROXY\s+([^;\s]+)/i.exec(list)?.[1];return address?/^[a-z]+:\/\//i.test(address)?address:'http://'+address:undefined}).catch(()=>undefined)
  const localAI = new LocalAIService(aiRoot,modelRuntime,inferenceResources,changed,(level,message,details)=>diagnostics.record(level,'local-ai',message,details),{proxy:systemProxy})
  const generationBackend = new ScheduledGenerationBackend(new ComfyUIGenerationBackend(generationRoot, (level, message, details) => diagnostics.record(level, 'h3', message, details), bundledGenerationPackages),inferenceResources)
  // AI 创作 understands references with the same model as every other model call (设置 → 对话与语音 → 谁来回答).
  const preparer = new H3IntentPreparer(join(aiRoot,'generation-intents'),new SharedModelStructured({router:{resolve:(id,revision)=>companionRouter.resolve(id,revision),chat:(input,choice,signal,delta,progress)=>companionRouter.chat(input,choice,signal,delta,progress)},current:()=>{if(!tuling)throw Error('图零零对话尚未就绪');return tuling.chatModelId()},ready:async()=>{if(!tuling)throw Error('图零零对话尚未就绪');return tuling.sharedModel()}}),createReferenceReader(join(generationRoot,'engines',h3RuntimeCatalog.id,h3RuntimeCatalog.python)))
  const generationSetup = new H3SetupManager(new H3RuntimeInstaller(generationRoot, h3RuntimeCatalog, fetch, nativePath), new H3ModelRepository(generationRoot, h3ModelCatalog), generationBackend)
  /** R027 第四期: 形象 tasks move on whenever a generation job changes (set once the looks exist). */
  let looksTick:(()=>Promise<void>)|undefined
  const generation = new GenerationService(store, generationBackend, ()=>{changed();void looksTick?.()}, (path, signal) => store.importFile(path, (id, kind) => probe(store, id, kind), 'generated', undefined, signal), (level, message, details) => diagnostics.record(level, 'h3', message, details), generationSetup, async () => {
    const licenseRoot = app.isPackaged ? join(resourceRoot, 'licenses') : join(resourceRoot, 'resources', 'licenses')
    const error = await shell.openPath(join(licenseRoot, 'MiniMax-H3-COMMUNITY-LICENSE.txt'))
    if (error) throw new Error(error)
  }, preparer)
  core = new Application(store, backend, nativePath, livelyPath, overlays, changed, async (purpose, paths) => {
    const generationImport = purpose === 'generation'
    const extensions = [...pictureExtensions, 'mp4', 'webm', 'mov', ...(generationImport ? ['wav', 'mp3', 'flac', 'm4a', 'aac', 'ogg'] : [])]
    const extensionOf = (path: string) => path.split('.').at(-1)?.toLowerCase() ?? ''
    // Files dropped on the window come with their paths; only picture / video (and for AI 创作 audio) files are taken.
    const files = paths?.length
      ? paths
      : (await dialog.showOpenDialog(main, { title: generationImport ? '导入 H3 参考素材' : '导入素材', properties: ['openFile', 'multiSelections'], filters: [{ name: generationImport ? '图片、视频与音频' : '图片与视频', extensions }] })).filePaths
    const imported = [], errors: string[] = []
    // R055: every failure gets a plain reason with the file name; never a silent nothing.
    for (const path of files) {
      const extension = extensionOf(path), name = basename(path)
      if (!existsSync(path)) { errors.push(`${name}：找不到这个文件`); continue }
      if (!extensions.includes(extension)) { errors.push(`${name}：不是支持的${generationImport ? '图片、视频或音频' : '图片或视频'}格式`); continue }
      const picture = pictureExtensions.includes(extension)
      try {
        const file = picture ? await importablePicture(path) : { path, cleanup: async () => {} }
        try { imported.push(await store.importFile(file.path, (id, kind) => probe(store, id, kind))) } finally { await file.cleanup() }
      } catch (error) {
        diagnostics.exception('media', '素材导入失败', error, { extension })
        errors.push(picture ? pictureError(path, error) : `${name}：${['mp4', 'webm', 'mov'].includes(extension) ? '视频' : '音频'}打不开，可能已损坏或编码不受支持`)
      }
    }
    // Nothing imported: the reason goes back to whoever asked (the picker shows it next to its buttons).
    if (!imported.length && errors.length) throw new AppError('import_failed', errors.join('\n'))
    if (errors.length) main.webContents.send('too:event', { type: 'notice', message: `有 ${errors.length} 个文件没有导入：\n${errors.join('\n')}` })
    return imported
  }, () => shell.openPath(dataDir), !smoke, {
    record: (level, scope, message, details) => diagnostics.record(level, scope, message, details),
    async copy(snapshot) {
      const report = diagnostics.copyReport(snapshot, {
        platform: process.platform,
        architecture: process.arch,
        assistant: core.assistant?.diagnostics(),
        windows: process.getSystemVersion(),
        locale: app.getLocale(),
        packaged: app.isPackaged,
        versions: { electron: process.versions.electron, chrome: process.versions.chrome, node: process.versions.node },
        gpu: app.getGPUFeatureStatus(),
        displays: screen.getAllDisplays().map(display => ({ bounds: display.bounds, workArea: display.workArea, scaleFactor: display.scaleFactor, primary: display.id === screen.getPrimaryDisplay().id }))
      }, value => clipboard.writeText(value))
      return { copied: true, characters: report.length }
    },
    async open() { const error = await shell.openPath(diagnostics.directory); if (error) throw new Error(error) }
  }, () => {
    const primaryId = screen.getPrimaryDisplay().id
    return screen.getAllDisplays()
      .sort((left, right) => Number(right.id === primaryId) - Number(left.id === primaryId))
      .map((display, index) => ({ id: String(display.id), index: index + 1, name: display.label?.trim() || `显示器 ${index + 1}`, primary: display.id === primaryId, bounds: display.bounds, physicalBounds: screen.dipToScreenRect(null, display.bounds), scaleFactor: display.scaleFactor }))
  }, generation, createMediaEditor(store, makeWindow, load, mediaHandlers, probe), localAI)
  core.eventPackages = new EventPackageService(store, {
    async save(name) {
      const result = await dialog.showSaveDialog(main, { title: '导出演出作品包', defaultPath: name, filters: [{ name: 'TooDesktop 作品包', extensions: ['zip'] }] })
      return result.canceled ? undefined : result.filePath
    },
    async open() {
      const result = await dialog.showOpenDialog(main, { title: '导入演出作品包', properties: ['openFile'], filters: [{ name: 'TooDesktop 作品包', extensions: ['zip'] }] })
      return result.canceled ? undefined : result.filePaths[0]
    },
    probe: (id, kind) => probe(store, id, kind)
  }, app.getVersion(), changed)
  // 2026-10-22：按用户要求暂时停用助手服务；不删除会话/配置，也不关闭 AI 创作共用的 localAI。
  /*
  core.assistant = new AgentService(join(dataDir, 'assistant'), { node: join(resourceRoot, app.isPackaged ? 'node/node.exe' : '.runtime/node/node.exe'), host: join(resourceRoot, app.isPackaged ? 'agent/agent-host.js' : 'out/main/agent-host.js') }, localAI, core, update => {
    if (main && !main.isDestroyed()) main.webContents.send('too:event', { type: 'assistant', update })
  }, (level, message, details) => diagnostics.record(level, 'assistant', message, details), {
    async reveal(path) { shell.showItemInFolder(path) },
    async chooseFolder() { if (!main) throw new Error('主窗口尚未就绪'); const result = await dialog.showOpenDialog(main, { title: '关联工作区文件夹', properties: ['openDirectory', 'createDirectory'] }); return result.canceled ? undefined : result.filePaths[0] },
    async folder(path) { const error = await shell.openPath(path); if (error) throw new Error('工作目录打开失败，请复制诊断') },
    browser: new AssistantBrowser(() => main, tabs => { if (main && !main.isDestroyed()) main.webContents.send('too:event',{type:'browser',tabs}) }),
    image: prepareAssistantImage
  }, new ModelRouter(join(dataDir, 'ai'), localAI, inferenceResources, {
    encrypt(value) { if (!safeStorage.isEncryptionAvailable()) throw new Error('系统密钥保护尚未就绪，无法保存API密钥'); return safeStorage.encryptString(value).toString('base64') },
    decrypt(value) { return safeStorage.decryptString(Buffer.from(value, 'base64')) }
  }))
  */
  // The legacy assistant remains paused. The orb gets a separate Pi store/session.
  const companionRoot=join(dataDir,'companion'),voiceResources=join(resourceRoot,app.isPackaged?'voice':'resources/voice')
  const publishCompanion=()=>{if(!companion)return;const event={type:'companion',state:companion.snapshot()};if(main&&!main.isDestroyed())main.webContents.send('too:event',event);for(const orb of launcher?.windows||[])orb.webContents.send('too:event',event)}
  companionVoice=new LocalVoice({root:join(dataDir,'voice'),resources:voiceResources,proxy:systemProxy,changed:publishCompanion,report:error=>diagnostics.exception('voice','本地语音未完成',error)})
  const secretCodec={encrypt:(value:string)=>{if(!safeStorage.isEncryptionAvailable())throw Error('系统密钥保护尚未就绪');return safeStorage.encryptString(value).toString('base64')},decrypt:(value:string)=>safeStorage.decryptString(Buffer.from(value,'base64'))}
  // Characters (docs/plans/characters-2026-11-20.md): the library owns them; chat, orb and voice read the active one.
  const libraryAsset=(id?:string)=>{if(!id)return undefined;try{return store.asset(id)}catch{return undefined}}
  /** The front view of a turnaround sheet (its left third) as a temporary PNG. */
  const frontView=async(path:string)=>{
    const sheet=await readPicture(path),{width,height}=sheet.getSize()
    const file=join(dataDir,'tmp',`front-${randomUUID()}.png`)
    mkdirSync(dirname(file),{recursive:true})
    writeFileSync(file,sheet.crop({x:0,y:0,width:Math.max(1,Math.floor(width/3)),height}).toPNG())
    return file
  }
  /** R060 (R047 fills it in): the local picture model behind studio.image; absent = 「本地还没下载生图模型」. */
  const localImage=():LocalImageService|undefined=>localImageEngine
  looksTick=async()=>{characters.tickClips(store.generationJobs())}
  const characters=core.characters=new CharacterLibrary({
    root:join(dataDir,'characters'),
    assets:{get:libraryAsset,path:id=>store.assetPath(id),importFile:path=>store.importFile(path,(id,kind)=>probe(store,id,kind)),remove:id=>store.deleteAsset(id)},
    outfits:{list:id=>core.desktop.characterOutfits(id),add:(id,name,assetId,dailies)=>core.desktop.addCharacterOutfit(id,name,assetId,dailies),removeAll:id=>core.desktop.removeCharacterOutfits(id),setArt:(outfitId,assetId)=>core.desktop.setCharacterOutfitArt(outfitId,assetId)},
    builtin:()=>({outfits:wardrobeOutfits('tuling').length,videos:tuling?.builtinClipCount()??0,outfitIds:wardrobeOutfits('tuling').map(o=>o.id)}),
    // R027: the outfit she wears now (her chat look follows it) — the selected one when it is hers, else her first.
    selectedOutfit:id=>{const mine=id==='tuling'?wardrobeOutfits('tuling').map(o=>o.id):core.desktop.characterOutfits(id).map(o=>o.id),selected=store.desktopState().selectedOutfitId;return mine.includes(selected)?selected:mine[0]},
    backup:{files:[join(dataDir,'tuling','settings.json')],states:{desktop:()=>store.desktopState()}},
    dialogs:{
      save:async name=>{const r=await dialog.showSaveDialog(main,{title:'导出角色',defaultPath:join(app.getPath('documents'),name.replace(/[\\/:*?"<>|]/g,'_')),filters:[{name:'TooDesktop 角色包',extensions:['toochar']}]});return r.canceled?undefined:r.filePath},
      open:async()=>{const r=await dialog.showOpenDialog(main,{title:'导入角色',properties:['openFile','multiSelections'],filters:[{name:'TooDesktop 角色包',extensions:['toochar']}]});return r.canceled?[]:r.filePaths.slice(0,10)},
    },
    draft:input=>{if(!tuling)throw Error('对话服务尚未就绪');return tuling.draftCharacter({name:input.name,description:input.description,...(input.image?{imagePath:store.assetPath(input.image.id,true)}:{})})},
    // D014: 图零零's default-skin picture, imported into the library once, for her AI-drawn outfits.
    builtinPicture:async()=>{
      const name='图零零（默认皮肤）.png',known=store.assets().find(a=>a.kind==='image'&&a.name===name)
      if(known)return known.id
      const source=app.isPackaged?join(resourceRoot,'characters','outfits','collection-v3','original4k-cover.png'):join(resourceRoot,'resources','characters','outfits','collection-v3','original4k-cover.png')
      if(!existsSync(source))throw new AppError('resource_missing','没有图零零的默认立绘（素材不随开源版发布），请用自己的图片添加装扮')
      const file=join(dataDir,'tmp',`tuling-${randomUUID()}`,name);mkdirSync(dirname(file),{recursive:true});copyFileSync(source,file)
      try{return (await store.importFile(file,(id,kind)=>probe(store,id,kind),'import')).id}finally{rmSync(dirname(file),{recursive:true,force:true})}
    },
    studio:{
      appearance:async input=>{if(!tuling)throw Error('对话服务尚未就绪');return tuling.draftAppearance(input)},
      image:async input=>{
        // User 11-22: the full-body picture is drawn from the turnaround's front view only. The sheet is front / side / back
        // left to right, so its first third goes in as the reference. References always go
        // to the picture model as pictures (never described in words first).
        const cut=input.front&&input.references[0]?await frontView(store.assetPath(input.references[0])):undefined
        const pictures=input.references.map((id,i)=>i===0&&cut?cut:store.assetPath(id))
        try{
        // Every character picture is drawn by the local picture model.
        const local=localImage?.()
        const status=await local?.status()
        if(!local||!status?.ready)throw new AppError('local_image_missing',status?.note||'本地还没下载生图模型，可在 设置 → 模型 下载')
        const file=await local.generate({prompt:input.prompt,aspectRatio:input.aspectRatio,resolution:input.resolution as '1K'|'2K'|'4K',...(input.background==='transparent'?{transparent:true}:{}),references:pictures,signal:AbortSignal.timeout(20*60_000)})
        try{return await store.importFile(file,(id,kind)=>probe(store,id,kind),'generated')}finally{rmSync(file,{force:true})}
        }finally{if(cut)rmSync(cut,{force:true})}
      },
    },
    generation:async(character,purpose,mood,hint)=>{const project=characterVideoProject(character,purpose,mood,hint,'768p');const reply=await core.request({type:'generation.project.save',project});if(!reply.ok)throw Error(reply.error);return project.id},
    changed,
    activated:()=>{void tuling?.characterChanged().catch(error=>diagnostics.exception('tuling','切换角色未完成',error));companion?.refreshPersona();void companion?.characterChanged().catch(error=>diagnostics.exception('companion','悬浮球切换角色未完成',error))},
    removed:id=>{void tuling?.forgetCharacter(id).catch(error=>diagnostics.exception('tuling','清理角色对话未完成',error));void companion?.forgetCharacter(id).catch(error=>diagnostics.exception('companion','清理悬浮球对话未完成',error))},
  })
  /** The active character as the chat and the voice need it (undefined = 图零零). */
  const chatCharacter=():ChatCharacter|undefined=>{
    const c=characters.active();if(!c)return undefined
    const video=(id?:string)=>{const a=libraryAsset(id);return a?.kind==='video'?{assetId:a.id,url:a.url,durationMs:a.durationMs||0}:undefined}
    const wav=(id?:string)=>{const a=libraryAsset(id);return a?.kind==='audio'&&/\.wav$/i.test(store.assetPath(a.id))?store.assetPath(a.id):undefined}
    return {
      id:c.id,name:c.name,card:c.card,portrait:libraryAsset(c.portraitAssetId??c.source.imageAssetId)?.url,avatar:c.avatarAssetId?libraryAsset(c.avatarAssetId)?.url:undefined,
      idle:characters.chatIdle(c.id).flatMap(id=>{const v=video(id);return v?[v]:[]}),
      actions:c.clips.actions.flatMap(a=>{const v=video(a.assetId);return v?[{...v,label:a.label}]:[]}),
      expressions:c.expressions.flatMap(e=>{const clip=video(e.clipAssetId),voicePath=wav(e.voiceAssetId);return clip||voicePath?[{mood:e.mood,...(clip?{clip}:{}),...(voicePath?{voicePath}:{})}]:[]}),
      voicePath:wav(c.voice.referenceAssetId),onlineVoice:c.voice.online,
    }
  }
  const companionRouter=new ModelRouter(join(dataDir,'ai'),localAI,inferenceResources,secretCodec)
  const games=new GameLauncher(()=>companion!.settings().games,url=>shell.openExternal(url))
  companion=new Companion({character:()=>characters.active()?.id??'tuling',onExchange:(id,user,reply)=>tuling?.rememberExchange(id,user,reply,'orb'),devices:()=>{const s=tuling?.snapshot().settings;return {microphone:s?.microphone||'',speaker:s?.speaker||''}},root:companionRoot,model:()=>tuling!.sharedModel(),voice:companionVoice,changed:publishCompanion,report:error=>diagnostics.exception('companion','图零零对话未完成',error),installedGames:installedSteamGames,chooseReference:async()=>{const result=await dialog.showOpenDialog(main,{title:'选择图零零音色参考 · 3–30秒清晰单人语音',properties:['openFile'],filters:[{name:'WAV 音频',extensions:['wav']}]});return result.canceled?undefined:result.filePaths[0]},agent:()=>new AgentService(join(companionRoot,'agent'),{node:join(resourceRoot,agentNode),host:join(resourceRoot,app.isPackaged?'agent/agent-host.js':'out/main/agent-host.js')},localAI,core,update=>companion?.update(update),(level,message,details)=>diagnostics.record(level,'companion',message,details),{games,beforeAction:(text,signal)=>companion!.beforeAction(text,signal),reveal:async path=>shell.showItemInFolder(path),folder:async path=>{const error=await shell.openPath(path);if(error)throw Error('工作目录打开失败')}},companionRouter,tuling?orbPersona(tuling.identity({user:true})):companionPersona,companionCompaction)})
  protocol.handle('too-voice',request=>{try{const file=companionVoice!.speechPath(request.url);return new Response(Readable.toWeb(createReadStream(file)) as unknown as BodyInit,{headers:{'Content-Type':'audio/wav','Content-Length':String(statSync(file).size),'Access-Control-Allow-Origin':'*','Cache-Control':'no-store'}})}catch{return new Response('',{status:404})}})
  // 图零零 voice / video chat page: too-voice engine (native/voice-engine) + the user's chosen model.
  const voiceExe=app.isPackaged?join(resourceRoot,'voice-engine','too-voice.exe'):join(resourceRoot,'native/voice-engine/bin/publish/win-x64/too-voice.exe')
  const modelsDir=process.env.TOO_MODELS_DIR||join(dataDir,'models')
  const llamaServer=app.isPackaged?join(resourceRoot,'llama','llama-server.exe'):join(resourceRoot,'.runtime/llama/llama-server.exe')
  const smallModel=new SmallChatModel({server:llamaServer,models:modelsDir,log:join(dataDir,'tuling-voice','llm.log')})
  const voiceClone=new VoiceClone({voice:()=>chatCharacter()?.voicePath,server:llamaServer,models:modelsDir,reference:join(voiceResources,'reference.wav'),log:join(dataDir,'tuling-voice','tts.log')})
  // R060 本地生图: Qwen-Image-2.1 Turbo through the bundled stable-diffusion.cpp Vulkan build (x64 only); the character studio's image step uses it in 本地 mode.
  const sdCli=app.isPackaged?join(resourceRoot,'sdcpp','sd-cli.exe'):join(resourceRoot,'.runtime/sdcpp/sd-cli.exe')
  let imageHardware:ReturnType<typeof detectHardware>|undefined
  const localImageEngine=new LocalImage({exe:sdCli,dir:join(modelsDir,'image'),tmp:join(dataDir,'tmp','local-image'),hardware:()=>imageHardware??=detectHardware(llamaServer),resources:inferenceResources,free:()=>tuling?.holdForImage()??(()=>{smallModel.stop();voiceClone.stop()})(),log:text=>diagnostics.record('info','local-image',text)})
  let tulingDevices='|'   // the orb follows 设置 → 对话与语音 → 麦克风 / 扬声器
  let tulingIdentity=''   // …and who she is (character, card, user card)
  const tulingVoice=new TooVoiceEngine({exe:voiceExe,bundled:join(voiceResources,'bundled-models'),dotnetRoot:dotnetPath,root:join(dataDir,'tuling-voice'),models:modelsDir,onEvent:event=>tuling?.voiceEvent(event),log:text=>diagnostics.record('info','tuling-voice',text)})
  tuling=new TulingChat({localImage:localImageEngine,character:chatCharacter,builtinIdle:()=>characters.chatIdle('tuling').flatMap(id=>{const a=libraryAsset(id);return a?.kind==='video'?[{assetId:a.id,url:a.url,durationMs:a.durationMs||0}]:[]}),look:()=>{const who=characters.active()?.id??'tuling';return who+':'+characters.chatIdle(who).join(',')},prefs:{get:id=>characters.prefs(id),set:(id,prefs)=>characters.setPrefs(id,prefs)},secrets:secretCodec,sampleRecording:join(voiceResources,'reference.wav'),fetch:net.fetch as typeof fetch,root:join(dataDir,'tuling'),clipsRoot:app.isPackaged?join(resourceRoot,'tuling-chat'):join(resourceRoot,'resources/tuling-chat'),router:companionRouter,small:smallModel,voice:tulingVoice,clone:voiceClone,pickModelFiles:async()=>{const r=await dialog.showOpenDialog(main,{title:'选择下载好的模型文件',properties:['openFile','multiSelections'],filters:[{name:'模型文件',extensions:['gguf','onnx','bz2','gz','tgz','zip']}]});return r.canceled?[]:r.filePaths},hardware:()=>detectHardware(llamaServer),asset:id=>{try{const a=store.asset(id);return {url:a.url,durationMs:a.durationMs,kind:a.kind}}catch{return undefined}},modelsDir,generationRoot,generationImported:async()=>{await generation.probe()},openFolder:async path=>{const error=await shell.openPath(path);if(error)throw Error('模型文件夹打开失败')},agent:persona=>new AgentService(join(dataDir,'tuling','agent'),{node:join(resourceRoot,agentNode),host:join(resourceRoot,app.isPackaged?'agent/agent-host.js':'out/main/agent-host.js')},localAI,core,update=>tuling?.update(update),(level,message,details)=>diagnostics.record(level,'tuling',message,details),{actions:tuling!.actions,games,confirm:(request,signal)=>tuling!.confirmTool(request,signal),reveal:async path=>shell.showItemInFolder(path),folder:async path=>{const error=await shell.openPath(path);if(error)throw Error('工作目录打开失败')}},companionRouter,persona,companionCompaction),changed:state=>{if(main&&!main.isDestroyed())main.webContents.send('too:event',{type:'tuling',state});const devices=state.settings.microphone+'|'+state.settings.speaker;if(devices!==tulingDevices){tulingDevices=devices;publishCompanion()}const who=[state.character.id,state.memory.revision,state.settings.persona,state.settings.customPersona,state.settings.userName,state.settings.userProfile].join('|');if(who!==tulingIdentity){if(tulingIdentity)companion?.refreshPersona();tulingIdentity=who}},report:error=>diagnostics.exception('tuling','图零零对话未完成',error)})
  void tuling.initialize().catch(error=>diagnostics.exception('tuling','图零零对话记录读取失败',error))
  if(!smoke)setTimeout(()=>void tuling?.preheat(),20000)   // after the desktop and built-in content are up
  protocol.handle('too-tuling',request=>{
    try{
      const url=new URL(request.url)
      if(url.hostname==='speech'){const id=/^\/([a-f0-9-]{36})\.wav$/.exec(url.pathname)?.[1];if(!id)throw Error('bad');const file=tulingVoice.speechPath(id);return new Response(Readable.toWeb(createReadStream(file)) as unknown as BodyInit,{headers:{'Content-Type':'audio/wav','Content-Length':String(statSync(file).size),'Cache-Control':'no-store'}})}
      // Clips go through net.fetch(file://) so the video element gets byte-range seeking.
      if(url.hostname==='clip')return net.fetch(pathToFileURL(tuling!.clipFile(decodeURIComponent(url.pathname.slice(1)))).toString(),{headers:request.headers})
    }catch{}
    return new Response('',{status:404})
  })
  handle('too:tuling',async(event,input:unknown)=>{
    if(event.sender.id!==main?.webContents.id||event.senderFrame!==event.sender.mainFrame)return{ok:false,error:'请求来源无效'}
    const parsed=tulingCommand.safeParse(input);if(!parsed.success)return{ok:false,error:'请求无效'}
    try{return await tuling!.command(parsed.data,file=>'too-tuling://clip/'+encodeURIComponent(file))}catch(error){diagnostics.exception('tuling','图零零请求未完成',error);return{ok:false,error:error instanceof AppError||error instanceof Error&&/^(请|语音|模型|麦克风|连接测试|在线语音)/.test(error.message)?error.message:'没有完成，请重试或复制诊断'}}
  })
  handle('too:companion',async(event,input:unknown)=>{
    const actor=event.sender.id===main?.webContents.id?'main':launcher?.owns(event.sender.id)?'orb':undefined
    if(!actor||event.senderFrame!==event.sender.mainFrame)return{ok:false,error:'请求来源无效'}
    const parsed=companionCommand.safeParse(input);if(!parsed.success||actor==='orb'&&!companionOrbCommands.has(parsed.data.type))return{ok:false,error:'此窗口不允许该操作'}
    try{return await companion!.command(parsed.data,actor)}catch(error){diagnostics.exception('companion','图零零请求未完成',error);return{ok:false,error:error instanceof Error&&/^(请|当前|没有|游戏|录音|参考|音色|回复|本地)/.test(error.message)?error.message:'请求没有完成，请重试或复制诊断'}}
  })
  await generation.probe()
  handle('too:request', async (event, command) => { const gameSurface=['rps-game','rps-controls'].includes(surfaces.get(event.sender.id)?.kind||'');if (event.senderFrame !== event.sender.mainFrame || (event.sender.id !== main?.webContents.id && !(launcher?.owns(event.sender.id) && interactionRequestTypes.has(command?.type)) && !(gameSurface&&rpsSurfaceRequests.has(command?.type)))) { diagnostics.record('warn', 'security', '拒绝非主界面的请求'); return { ok: false, code: 'forbidden', error: '请求来源无效' } }; const reply = await core.request(command); if(launcher?.owns(event.sender.id))launcher.publish(); if (reply.ok && command.type === 'desktop.layout') { const layout = desktopLayoutSchema.parse(reply.data); try { layout.taskbars = await captureTaskbars(layout) } catch (error) { diagnostics.exception('desktop-preview', '任务栏预览读取失败', error); return { ok: false, code: 'capture_failed', error: '任务栏预览读取失败，请重试刷新桌面并复制诊断' } }; return { ok: true, data: layout } }; return reply })
  handle('too:interaction-ui',async(event,action:unknown)=>{
    if(event.senderFrame!==event.sender.mainFrame||!launcher?.owns(event.sender.id))return {ok:false,code:'forbidden',error:'请求来源无效'}
    const parsed=interactionUiSchema.safeParse(action);if(!parsed.success)return {ok:false,code:'invalid_request',error:'无效的互动窗口操作'}
    try{await launcher.action(parsed.data);return {ok:true}}catch(error){diagnostics.exception('interaction-widget','互动窗口操作失败',error);return {ok:false,code:'interaction_failed',error:String(error)}}
  })
  ipcMain.handle('too:surface', event => surfaces.get(event.sender.id) || { kind: 'main' })
  listen('too:media', (event, message) => { if (event.senderFrame === event.sender.mainFrame && message && typeof message === 'object') mediaHandlers.get(event.sender.id)?.(message) })
  const branding = app.isPackaged ? join(resourceRoot, 'branding') : join(resourceRoot, 'resources/branding')
  const workArea = screen.getDisplayNearestPoint(screen.getCursorScreenPoint()).workArea
  const width = Math.min(1600, workArea.width), height = Math.min(1000, workArea.height)
  main = makeWindow({ x: workArea.x + Math.floor((workArea.width - width) / 2), y: workArea.y + Math.floor((workArea.height - height) / 2), width, height, minWidth: Math.min(1060, workArea.width), minHeight: Math.min(720, workArea.height), title: 'TooDesktop', titleBarStyle: 'hidden', titleBarOverlay: { height: 44 }, icon: join(branding, 'TooDesktop.ico'), backgroundColor: '#191919', show: false, autoHideMenuBar: true }, { kind: 'main' })
  ipcMain.on('too:window-chrome', (event, palette: unknown) => {
    if (event.sender !== main.webContents || event.senderFrame !== main.webContents.mainFrame || !palette || typeof palette !== 'object') return
    const { background, foreground, height, appearance: chosen } = palette as Record<string, unknown>
    if ((chosen === 'system' || chosen === 'light' || chosen === 'dark') && chosen !== appearance) { appearance = chosen; desktopHost?.broadcast('too:event', { type: 'appearance', preference: chosen }) }
    if (typeof background !== 'string' || typeof foreground !== 'string' || !/^#[\da-f]{6}$/i.test(background) || !/^#[\da-f]{6}$/i.test(foreground)) return
    // The page scales with large windows (appearance.ts); the native caption buttons follow its title bar height.
    const barHeight = typeof height === 'number' && Number.isInteger(height) && height >= 44 && height <= 64 ? height : 44
    main.setTitleBarOverlay({ color: background, symbolColor: foreground, height: barHeight })
  })
  main.webContents.session.setPermissionRequestHandler((contents,permission,callback,details)=>{const owned=contents===main.webContents||!!launcher?.owns(contents.id);callback(owned&&permission==='media'&&'mediaTypes' in details&&!!details.mediaTypes?.length&&details.mediaTypes.every(type=>type==='audio'))})
  void companion.initialize().catch(error=>diagnostics.exception('companion','对话记录读取失败',error))
  // docs/contracts/desktop-host-v1.md. Checks keep local surfaces unless TOO_DESKTOP_HOST=1 asks for the host.
  if(!smoke||process.env.TOO_DESKTOP_HOST==='1'){
    const mediaTypes:Record<string,string>={png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',webp:'image/webp',mp4:'video/mp4',webm:'video/webm',mov:'video/quicktime',wav:'audio/wav',mp3:'audio/mpeg',flac:'audio/flac',m4a:'audio/mp4',aac:'audio/aac',ogg:'audio/ogg'}
    const typed=(path:string,cache:string)=>({path,type:mediaTypes[path.split('.').at(-1)?.toLowerCase()||'']||'application/octet-stream',cache})
    resolveRemoteMedia=href=>{
      const url=new URL(href)
      if(url.protocol==='too-asset:'){const match=/^\/([a-f0-9-]{36})(\/thumb)?$/i.exec(url.pathname);return url.hostname==='media'&&match?typed(store.assetPath(match[1],!!match[2]),'private, max-age=3600'):undefined}
      if(url.protocol==='too-rps:'){const path=rpsMediaFile(rpsDirectory,href);return path?typed(path,'private, max-age=3600'):undefined}
      if(url.protocol==='too-voice:')return typed(companionVoice!.speechPath(href),'no-store')
      if(url.protocol==='too-tuling:'){
        if(url.hostname==='speech'){const id=/^\/([a-f0-9-]{36})\.wav$/.exec(url.pathname)?.[1];return id?typed(tulingVoice.speechPath(id),'no-store'):undefined}
        if(url.hostname==='clip')return typed(tuling!.clipFile(decodeURIComponent(url.pathname.slice(1))),'private, max-age=3600')
      }
      return undefined
    }
    desktopHost=new DesktopHost({
      executable:process.execPath,args:[...(app.commandLine.hasSwitch('no-sandbox')?['--no-sandbox']:[]),...(app.isPackaged?[]:[app.getAppPath()])],env:{...process.env,TOO_DATA_DIR:dataDir},
      log:(level,message,details)=>diagnostics.record(level,'desktop-host',message,details),
      invoke:async(id,channel,args)=>{const handler=remoteHandlers.get(channel);return handler?handler(remoteEvent(id),...args):{ok:false,error:'请求来源无效'}},
      emit:(id,channel,args)=>remoteListeners.get(channel)?.(remoteEvent(id),...args),
      resolve:async url=>{try{return resolveRemoteMedia(url)}catch{return undefined}},
      console:(id,level,message,line,source)=>rendererConsole(surfaces.get(id)?.kind||'desktop-host',level,message,line,source),
    })
    desktopHost.start()
  }
  if(!smoke||desktopCheck&&process.env.TOO_WARDROBE_CHECK_SCOPE==='interaction')launcher=new InteractionLauncher({core,nativePath,create:(state,panelOnly=false)=>surfaceWindow({width:56,height:56,focusable:panelOnly,frame:false,thickFrame:false,transparent:true,resizable:false,skipTaskbar:true,hasShadow:false,show:false,autoHideMenuBar:true,title:'TooDesktop · 桌面互动'}, {kind:'interaction-launcher',state,panelOnly}),load,openApp:()=>{if(main.isMinimized())main.restore();main.show();main.focus()},failed:error=>{diagnostics.exception('interaction-widget','桌面互动悬浮球无法显示',error);main.webContents.send('too:event',{type:'notice',message:'桌面互动悬浮球无法显示，请复制诊断；底部「互动」仍可使用。'})}})
  if(!smoke||desktopCheck&&process.env.TOO_WARDROBE_CHECK_SCOPE==='loading'){
    desktopLoading=new DesktopLoadingController({nativePath,load,visibility:visible=>launcher?.setSuspended(visible),create:(bounds,ready)=>{
      const win=surfaceWindow({...bounds,show:false,frame:false,thickFrame:false,transparent:false,backgroundColor:'#ffedf4',hasShadow:false,resizable:false,skipTaskbar:true,focusable:false,alwaysOnTop:false,autoHideMenuBar:true,title:'TooDesktop · 桌面加载'}, {kind:'desktop-loading'})
      mediaHandlers.set(win.webContents.id,message=>{if(message.type==='ready')ready();else if(message.type==='error'&&typeof message.error==='string')ready(new Error(message.error.slice(0,2000)))})
      return win
    },failed:error=>{diagnostics.exception('desktop-loading','桌面加载画面无法显示',error);if(!main.isDestroyed())main.webContents.send('too:event',{type:'notice',message:'桌面加载画面无法显示，请复制诊断信息。'})}})
    core.setDesktopLoading(desktopLoading)
  }
  main.on('close', event => { if (!quitting && !smoke) { event.preventDefault(); main.hide() } })
  const icon = nativeImage.createFromPath(join(branding, 'icon-32.png'))
  tray = new Tray(icon); tray.setToolTip('TooDesktop'); tray.setContextMenu(Menu.buildFromTemplate([{ label: '打开 TooDesktop', click: () => main.show() }, { label: '结束当前演出', click: () => { void core.events.cancel() } }, { type: 'separator' }, { label: '退出', click: () => app.quit() }]))
  tray.on('double-click', () => main.show())
  server = await startApi(core)
  await load(main, smoke ? { tours: 'off' } : {})   // R042: automated checks run without the first-visit tours
  if (!smoke) {
    main.maximize()
    main.show()
    diagnostics.record('info', 'window', '主窗口默认最大化打开', { maximized: main.isMaximized(), bounds: main.getBounds(), normalBounds: main.getNormalBounds(), workArea })
  }
  const samples = app.isPackaged ? join(resourceRoot, 'samples') : join(resourceRoot, 'resources/samples')
  const fresh = !store.assets().length
  if (smoke && !builtinCheck && !desktopCheck && fresh && existsSync(samples)) for (const file of readdirSync(samples).filter(file => /\.(png|webm|mp4)$/i.test(file))) await store.importFile(join(samples, file), (id, kind) => probe(store, id, kind), 'sample').catch(error => console.error('sample_import', error))
  if (!smoke || builtinCheck || desktopCheck) {
    const builtinDir = app.isPackaged ? join(resourceRoot, 'builtin-events') : join(resourceRoot, 'resources/builtin-events')
    if (!builtinMediaPresent(builtinDir)) core.health.push({ id: 'builtin-events', label: '内置演出', status: 'missing', detail: '没有图零零的内置视频（素材不随开源版发布）。可以在衣橱的「本套内容」里为装扮添加自己的视频。' })
    else try { await ensureBuiltinEvents(store, core.eventPackages, builtinDir) }
    catch (error) { diagnostics.exception('builtin-events', '内置演出准备失败', error); core.health.push({ id: 'builtin-events', label: '内置演出', status: 'error', detail: '内置演出准备失败，请复制诊断。下次启动会重试未完成的作品。' }) }
  }
  core.desktop.initializeCatalog()
  // R027: characters from before the change get their picture as their default outfit (once).
  try{characters.ensureDefaultOutfits()}catch(error){diagnostics.exception('characters','默认服装没有建好',error)}
  core.music=new MusicMode({store,dataRoot:dataDir,nativePath,desktop:core.desktop,events:core.events,displays:()=>core.snapshot().displays,settings:(paused,volume)=>backend.settings(paused,volume),changed,report:(message,error)=>diagnostics.exception('music',message,error)})
  if(!smoke||builtinCheck)try{await core.music.install(app.isPackaged?join(resourceRoot,'music'):join(resourceRoot,'resources/music'),(id,kind)=>probe(store,id,kind))}catch(error){diagnostics.exception('music','音乐视频准备失败',error)}
  if(!smoke)core.music.listen()
  // 图零零's 猜拳 videos are not part of the open-source repository; without them the game stays unavailable.
  const rpsMediaPresent=(()=>{try{const c=JSON.parse(readFileSync(join(rpsDirectory,'catalog.json'),'utf8')) as {media?:{file:string}[]};return !!c.media?.[0]&&existsSync(join(rpsDirectory,c.media[0].file))}catch{return false}})()
  if(rpsMediaPresent)try{core.rps=new RpsGame({media:loadRpsCatalog(rpsDirectory),desktop:core.desktop,events:core.events,displays:()=>core.snapshot().displays,settings:(paused,volume)=>backend.settings(paused,volume),changed,ready:()=>core.wallpaperStatus.endsWith('已启用'),report:(message,error)=>diagnostics.exception('rps',message,error),presented:()=>{if(main.isVisible()&&!main.isMinimized())main.minimize()}})}catch(error){diagnostics.exception('rps','猜拳视频准备失败',error)}
  changed()
  if (smoke) {
    try {
      await new Promise(resolve => setTimeout(resolve, 1000))
      if(desktopCheck&&process.env.TOO_WARDROBE_CHECK_SCOPE==='loading')await runDesktopLoadingCheck(main,core,dataDir,backend,desktopLoading!)
      else if(desktopCheck&&process.env.TOO_WARDROBE_CHECK_SCOPE==='interaction')await runInteractionCheck(main,core,dataDir,backend,launcher!,changed)
      else if (desktopCheck) await runDesktopCheck(main, core, dataDir, backend)
      else if (builtinCheck) await checkBuiltinEvents(main, core, dataDir, join(resourceRoot, 'resources/builtin-events'))
      else if (studioReview) {
        const directory = process.env.TOO_STUDIO_REVIEW_MEDIA
        if (!directory || resolve(directory) === resolve(dataDir)) throw new Error('Specify a separate TOO_STUDIO_REVIEW_MEDIA directory for the visual fixture')
        const media: Asset[] = []
        for (const file of readdirSync(directory).filter(file => /\.(jpg|png|mp4)$/i.test(file)).sort()) media.push(await store.importFile(join(directory,file),(id,kind)=>probe(store,id,kind)))
        await runStudioReview(main,core,dataDir,media)
      }
      else if (visualCheck) await runVisualCheck(core, dataDir)
      else if (videoCheck) await runVideoCheck(main,core,dataDir,overlays,async()=>{const source=store.assets().find(a=>a.kind==='video')!;await store.importFile(store.assetPath(source.id),(id,kind)=>probe(store,id,kind));changed()})
      else if (editorCheck) await runEditorCheck(main, core, dataDir)
      else if (assistantCheck) await runAssistantCheck(main, core, dataDir, diagnostics)
      else if (generationCheck) await runGenerationCheck(main, core, dataDir)
      else if (iconPerformanceCheck) await runIconPerformanceCheck(store, dataDir, branding, makeWindow, load, mediaHandlers)
      else await runSmoke(main, core, dataDir, overlays, nativePath)
      app.quit()
    } catch (error) { console.error(error); app.exit(1) }
  } else { void core.start() }
}).catch(error => {
  if (sandboxRelaunched) return
  console.error(error)
  const report = diagnostics.createFailureReport(error, { platform: process.platform, architecture: process.arch, windows: process.getSystemVersion(), packaged: app.isPackaged, versions: process.versions })
  const choice = dialog.showMessageBoxSync({ type: 'error', title: 'TooDesktop 启动失败', message: 'TooDesktop 无法完成启动', detail: `${error instanceof Error ? error.message : String(error)}\n\n诊断报告已保存到：\n${diagnostics.reportPath}`, buttons: ['复制诊断信息', '退出'], defaultId: 0, cancelId: 1, noLink: true })
  if (choice === 0) clipboard.writeText(report)
  app.exit(1)
})
