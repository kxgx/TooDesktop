import { execFile, spawn, type ChildProcess } from 'node:child_process'
import { promisify } from 'node:util'
import { resolve,dirname,sep } from 'node:path'
import { readdir } from 'node:fs/promises'
import { userInfo } from 'node:os'
import { AppError } from '../core/store.ts'
import { dotnetRuntimeEnvironment } from './dotnet-runtime.ts'

const exec = promisify(execFile)
const delay = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
type EngineProcess = { ProcessId: number; ExecutablePath: string | null }
export const LIVELY_STARTUP_TIMEOUT_MS = 12000

export async function livelyProcess(executable: string): Promise<number | undefined> {
  const script = '[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); $taskSessionId = (Get-Process -Id $PID).SessionId; ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process -Filter "name = \'Lively.exe\'" | Where-Object { $_.SessionId -eq $taskSessionId } | Select-Object ProcessId, ExecutablePath)'
  const { stdout } = await exec('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { windowsHide: true, timeout: 8000, maxBuffer: 256000 })
  const processes = JSON.parse(stdout.replace(/^\uFEFF/, '')) as EngineProcess[]
  if (processes.some(p => !p.ExecutablePath || resolve(p.ExecutablePath).toLowerCase() !== resolve(executable).toLowerCase()))
    throw new AppError('backend_conflict', '电脑上另一个 Lively 壁纸程序正在运行，TooDesktop 用不了壁纸。请在任务栏右下角找到 Lively 图标，右键退出后再试')
  return processes[0]?.ProcessId
}

export async function livelyCommand(executable: string, args: string[], dotnetRoot?: string) {
  try { await exec(executable, args, { windowsHide: true, timeout: 8000, maxBuffer: 256000, env: dotnetRoot ? dotnetRuntimeEnvironment(dotnetRoot) : process.env }) }
  catch (error) { throw new AppError('backend_unavailable', `壁纸引擎调用失败：${error instanceof Error ? error.message : error}`) }
}
export async function hasLivelyPlayers(executable:string){
  const script='[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new();$taskSession=(Get-Process -Id $PID).SessionId;ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process -Filter "Name LIKE \'Lively.Player%\'" | Where-Object {$_.SessionId -eq $taskSession} | Select-Object ExecutablePath)'
  const {stdout}=await exec('powershell.exe',['-NoProfile','-NonInteractive','-Command',script],{windowsHide:true,timeout:8000,maxBuffer:256000})
  const root=(resolve(dirname(executable))+sep).toLowerCase()
  return (JSON.parse(stdout.replace(/^\uFEFF/,'')) as {ExecutablePath:string|null}[]).some(p=>!p.ExecutablePath||resolve(p.ExecutablePath).toLowerCase().startsWith(root))
}

export function isAlive(pid: number | undefined) {
  if (!pid) return false
  try { process.kill(pid, 0); return true } catch { return false }
}

export async function launchLively(executable: string, dotnetRoot?: string): Promise<ChildProcess> {
  // Start only the core. Background preferences prevent its UI from appearing;
  // automation commands are sent after the named-pipe server is ready.
  const child = spawn(executable, [], { windowsHide: true, detached: false, stdio: 'ignore', env: dotnetRoot ? dotnetRuntimeEnvironment(dotnetRoot) : process.env })
  await new Promise<void>((resolve, reject) => { child.once('spawn', resolve); child.once('error', reject) })
  child.unref()
  return child
}

export async function waitLivelyReady(pid: number, timeoutMs = LIVELY_STARTUP_TIMEOUT_MS) {
  const pipeName = `Grpc_LIVELY:DESKTOPWALLPAPERSYSTEM${userInfo().username}`
  const attempts = Math.max(1, Math.ceil(timeoutMs / 200))
  for (let attempt = 0; attempt < attempts; attempt++) {
    if (!isAlive(pid)) throw new AppError('backend_unavailable', '壁纸引擎启动后提前退出')
    if ((await readdir('\\\\.\\pipe\\')).some(name => name.toLowerCase() === pipeName.toLowerCase())) return
    await delay(200)
  }
  throw new AppError('backend_unavailable', `壁纸引擎在 ${Math.ceil(timeoutMs / 1000)} 秒内未完成启动`)
}

export async function shutdownLively(executable: string, pid: number, dotnetRoot?: string) {
  if (!isAlive(pid)) return
  if (await livelyProcess(executable) !== pid) throw new AppError('backend_conflict', '壁纸引擎进程已变化，未关闭其他进程')
  await livelyCommand(executable, ['app', '--shutdown', 'true'], dotnetRoot)
  for (let attempt = 0; attempt < 40; attempt++) {
    if (!isAlive(pid)) return
    await delay(200)
  }
  throw new AppError('backend_unavailable', '壁纸引擎未在退出期限内关闭')
}
