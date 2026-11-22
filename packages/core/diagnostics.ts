import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, join, resolve } from 'node:path'
import type { Snapshot } from '../contracts/index.ts'

export type DiagnosticLevel = 'info' | 'warn' | 'error'
export type DiagnosticDetails = Record<string, unknown>
export type DiagnosticEnvironment = Record<string, unknown>

function errorValue(error: unknown) {
  if (error instanceof Error) return { name: error.name, message: error.message, stack: error.stack }
  return { message: String(error) }
}

function tail(path: string, limit: number) {
  const text = readFileSync(path, 'utf8')
  return text.length > limit ? `[仅保留最后 ${limit} 个字符]\n${text.slice(-limit)}` : text
}

function escapePattern(value: string) { return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') }

export class DiagnosticLog {
  readonly directory: string
  readonly logPath: string
  readonly reportPath: string
  private replacements: { value: string; label: string }[]

  // The desktop host process shares this log but never rotates it (docs/contracts/desktop-host-v1.md).
  constructor(private root: string, private version: string, private livelyProfile: string, paths: string[] = [], options: { rotate?: boolean } = {}) {
    this.directory = join(root, 'logs')
    this.logPath = join(this.directory, 'too-desktop.log')
    this.reportPath = join(this.directory, 'diagnostic-latest.txt')
    mkdirSync(this.directory, { recursive: true })
    this.replacements = [
      { value: root, label: '%DATA%' },
      { value: livelyProfile, label: '%LIVELY_PROFILE%' },
      { value: process.env.USERPROFILE || '', label: '%USERPROFILE%' },
      ...paths.map((value, index) => ({ value, label: `%APP_PATH_${index + 1}%` }))
    ].filter(item => item.value).sort((a, b) => b.value.length - a.value.length)
    if (options.rotate !== false) this.rotate()
  }

  private rotate() {
    try {
      if (!existsSync(this.logPath) || statSync(this.logPath).size < 2 * 1024 * 1024) return
      const previous = join(this.directory, 'too-desktop.previous.log')
      rmSync(previous, { force: true })
      renameSync(this.logPath, previous)
    } catch {}
  }

  private sanitize(value: string) {
    let result = value
    for (const replacement of this.replacements) {
      const forms = new Set([replacement.value, replacement.value.replaceAll('\\', '/')])
      for (const form of forms) result = result.replace(new RegExp(escapePattern(form), 'gi'), () => replacement.label)
    }
    return result
      .replace(/(Bearer\s+)[^\s"']+/gi, '$1[已脱敏]')
      .replace(/((?:"|')?(?:token|authorization)(?:"|')?\s*[:=]\s*(?:"|')?)[^\s,"'}]+/gi, '$1[已脱敏]')
      .replace(/\b[a-f0-9]{64}\b/gi, '[已脱敏的64位值]')
  }

  record(level: DiagnosticLevel, scope: string, message: string, details?: DiagnosticDetails) {
    try {
      const entry = { at: new Date().toISOString(), level, scope, message, ...(details ? { details } : {}) }
      appendFileSync(this.logPath, `${this.sanitize(JSON.stringify(entry, (_key, value) => value instanceof Error ? errorValue(value) : value))}\n`, 'utf8')
    } catch {}
  }

  exception(scope: string, message: string, error: unknown, details: DiagnosticDetails = {}) {
    this.record('error', scope, message, { ...details, error: errorValue(error) })
  }

  private latestLivelyLog() {
    try {
      const directory = join(this.livelyProfile, 'logs')
      const files = readdirSync(directory).filter(file => /\.txt$/i.test(file)).map(file => ({ file, path: join(directory, file), time: statSync(join(directory, file)).mtimeMs })).sort((a, b) => b.time - a.time)
      if (!files[0]) return '未找到 Lively 日志。'
      return `文件：${basename(files[0].path)}\n${tail(files[0].path, 32000)}`
    } catch (error) { return `读取 Lively 日志失败：${errorValue(error).message}` }
  }

  private latestComfyLog() {
    const path = join(this.root, 'generation', 'logs', 'comfyui.log')
    try { return existsSync(path) ? tail(path, 32000) : '未找到 ComfyUI 日志。' }
    catch (error) { return `读取 ComfyUI 日志失败：${errorValue(error).message}` }
  }

  createReport(snapshot: Snapshot, environment: DiagnosticEnvironment = {}) {
    const profile = snapshot.desktop.activeMode ? snapshot.desktop.profiles[snapshot.desktop.activeMode] : undefined
    const settings = profile?.settings || snapshot.settings
    const selected = snapshot.assets.find(asset => asset.id === settings.wallpaperId)
    const state = {
      health: snapshot.health,
      localAI: snapshot.localAI,
      localAIModels: snapshot.localAIModels,
      wallpaper: { status: snapshot.wallpaperStatus, selected: Boolean(selected), kind: selected?.kind, paused: settings.paused, volume: settings.volume, rotationCount: settings.rotationIds.length },
      desktop: { activeMode: snapshot.desktop.activeMode, currentKind: profile?.current?.kind, profiles: Object.fromEntries(Object.entries(snapshot.desktop.profiles).map(([mode,p])=>[mode,{autoPlay:p.autoPlay,playlists:p.playlists.length,items:p.playlists.reduce((n,l)=>n+l.items.length,0)}])) },
      event: snapshot.event,
      library: { assets: snapshot.assets.length, drafts: snapshot.drafts.length, published: snapshot.published.length },
      generation: { runtime: snapshot.h3Runtime, attention: snapshot.generationAttention, projects: snapshot.generationProjects.length, jobs: snapshot.generationJobs.map(job => ({ id: job.id, state: job.state, progress: job.progress, stage: job.stage, error: job.error })) },
      localApi: snapshot.apiPort ? 'running' : 'stopped'
    }
    const appLog = existsSync(this.logPath) ? tail(this.logPath, 64000) : '当前没有应用日志。'
    const report = this.sanitize([
      'TooDesktop 诊断报告',
      `生成时间：${new Date().toISOString()}`,
      `应用版本：${this.version}`,
      '',
      '【运行环境】',
      JSON.stringify(environment, null, 2),
      '',
      '【当前状态】',
      JSON.stringify(state, null, 2),
      '',
      '【TooDesktop 最近日志】',
      appLog,
      '',
      '【Lively 最新日志】',
      this.latestLivelyLog(),
      '',
      '【ComfyUI 最新日志】',
      this.latestComfyLog()
    ].join('\n'))
    writeFileSync(this.reportPath, report, 'utf8')
    this.record('info', 'diagnostics', '诊断报告已生成', { report: resolve(this.reportPath), characters: report.length })
    return report
  }

  copyReport(snapshot: Snapshot, environment: DiagnosticEnvironment, writeText: (report: string) => void) {
    const report = this.createReport(snapshot, environment)
    writeText(report)
    this.record('info', 'diagnostics', '诊断报告已复制', { characters: report.length })
    return report
  }

  createFailureReport(error: unknown, environment: DiagnosticEnvironment = {}) {
    this.exception('application', '应用启动失败', error)
    const report = this.sanitize([
      'TooDesktop 启动失败诊断报告',
      `生成时间：${new Date().toISOString()}`,
      `应用版本：${this.version}`,
      '',
      '【启动错误】',
      JSON.stringify(errorValue(error), null, 2),
      '',
      '【运行环境】',
      JSON.stringify(environment, null, 2),
      '',
      '【TooDesktop 最近日志】',
      existsSync(this.logPath) ? tail(this.logPath, 64000) : '当前没有应用日志。',
      '',
      '【Lively 最新日志】',
      this.latestLivelyLog()
    ].join('\n'))
    writeFileSync(this.reportPath, report, 'utf8')
    return report
  }
}
