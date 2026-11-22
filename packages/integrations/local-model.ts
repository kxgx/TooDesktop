import { spawn, execFile, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, mkdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import modelConfig from '../../config/models.json' with { type: 'json' }
import runtimeConfig from '../../config/runtimes.json' with { type: 'json' }

export const MODEL = modelConfig.language.model
export const MODEL_ENDPOINT = modelConfig.language.endpoint
export const MODEL_CONTEXT = modelConfig.language.contextLength

export function localUrl(value: string): URL {
  const url = new URL(value)
  if (!['http:', 'ws:'].includes(url.protocol) || !['127.0.0.1', '[::1]', 'localhost'].includes(url.hostname) || url.username || url.password) {
    throw new Error('模型服务必须使用本机环回地址')
  }
  return url
}

export async function localJson<T>(endpoint: string, path: string, body?: unknown, signal?: AbortSignal, timeoutMs = 5000): Promise<T> {
  const base = localUrl(endpoint)
  if (!path.startsWith('/') || path.startsWith('//')) throw new Error('无效的本地 API 路径')
  const response = await fetch(new URL(path, base), {
    method: body === undefined ? 'GET' : 'POST',
    headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    redirect: 'error',
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(timeoutMs)]) : AbortSignal.timeout(timeoutMs)
  })
  if (!response.ok) throw new Error(`本地服务 ${response.status}: ${(await response.text()).slice(0, 600)}`)
  return response.json() as Promise<T>
}

export function childEnvironment(): NodeJS.ProcessEnv {
  const keys = ['PATH', 'Path', 'SystemRoot', 'SYSTEMROOT', 'WINDIR', 'TEMP', 'TMP', 'COMSPEC', 'PATHEXT', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'ProgramData', 'HTTPS_PROXY']
  const result: NodeJS.ProcessEnv = {}
  for (const key of keys) if (process.env[key]) result[key] = process.env[key]
  result.NO_PROXY = 'localhost,127.0.0.1,::1'
  return result
}

export class LocalModelRuntime {
  root: string
  process?: ChildProcess
  constructor(root: string, public paths = { runtime: join(root, '.runtime', 'ollama'), models: join(root, '.runtime', 'models'), profile: join(root, '.runtime', 'ollama-home'), logs: join(root, '.data', 'logs') }) { this.root = root }

  async start() {
    if (this.process && this.process.exitCode === null) return
    const directory = this.paths.runtime
    const executable = join(directory, 'ollama.exe')
    const manifest = runtimeConfig
    if (!existsSync(executable) || !existsSync(join(directory, '.verified-sha256')) || readFileSync(join(directory, '.verified-sha256'), 'utf8').trim() !== manifest.ollama.sha256) {
      throw new Error('Ollama 运行器尚未下载并校验，请先完成本地模型安装')
    }
    const occupied = await localJson(MODEL_ENDPOINT, '/api/version').then(() => true, () => false)
    if (occupied) throw new Error('11435 端口已有模型服务。请先结束该服务，再由 too desktop 启动独立的本地运行器。')
    const profile = this.paths.profile
    const logs = this.paths.logs
    mkdirSync(profile, { recursive: true })
    mkdirSync(logs, { recursive: true })
    const log = createWriteStream(join(logs, 'ollama.log'), { flags: 'a' })
    const child = spawn(executable, ['serve'], {
      cwd: directory, windowsHide: true,
      env: { ...childEnvironment(), HTTPS_PROXY: '', HTTP_PROXY: '', ALL_PROXY: '', USERPROFILE: profile, HOME: profile, APPDATA: join(profile, 'AppData', 'Roaming'), LOCALAPPDATA: join(profile, 'AppData', 'Local'), OLLAMA_HOST: '127.0.0.1:11435', OLLAMA_MODELS: this.paths.models, OLLAMA_NO_CLOUD: '1', OLLAMA_FLASH_ATTENTION: '1', OLLAMA_KV_CACHE_TYPE: 'q8_0', OLLAMA_CONTEXT_LENGTH: String(MODEL_CONTEXT), OLLAMA_NUM_PARALLEL: '1', OLLAMA_MAX_LOADED_MODELS: '1', OLLAMA_KEEP_ALIVE: '5m' },
      stdio: ['ignore', 'pipe', 'pipe']
    })
    this.process = child
    child.stdout?.pipe(log, { end: false })
    child.stderr?.pipe(log, { end: false })
    let startupLog = ''
    let cloudDisabled = false
    let listening = false
    const observe = (chunk: Buffer) => {
      startupLog = (startupLog + chunk.toString('utf8')).slice(-32768)
      cloudDisabled ||= startupLog.includes('Ollama cloud disabled: true')
      listening ||= startupLog.includes('Listening on 127.0.0.1:11435')
    }
    child.stdout?.on('data', observe)
    child.stderr?.on('data', observe)
    let launchError: Error | undefined
    child.on('error', error => { launchError = error })
    child.once('close', () => { log.end(); if (this.process === child) this.process = undefined })
    try {
      for (let attempt = 0; attempt < 80; attempt++) {
        if (launchError) throw launchError
        if (child.exitCode !== null) throw new Error(`Ollama 启动失败（${child.exitCode}），请查看运行日志`)
        if (cloudDisabled && listening && await localJson(MODEL_ENDPOINT, '/api/version').then(() => true, () => false)) return
        await new Promise(resolve => setTimeout(resolve, 250))
      }
      throw new Error('Ollama 启动超时')
    } catch (error) { await this.stop(); throw error }
  }

  async stop() {
    const child = this.process
    if (!child || child.exitCode !== null || !child.pid) return
    if (process.platform === 'win32') {
      await new Promise<void>((resolve, reject) => {
        execFile(join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true }, error => {
          if (!error || child.exitCode !== null) { resolve(); return }
          // taskkill may report an already-exited runner before Node receives the
          // server's exit event. Confirm that event before reporting cleanup failure.
          const exited = () => { clearTimeout(timer); resolve() }
          const timer = setTimeout(() => {
            child.removeListener('exit', exited)
            if (child.exitCode !== null) resolve()
            else reject(new Error(`无法结束本产品的 Ollama 进程树：${error.message}`))
          }, 1000)
          child.once('exit', exited)
        })
      })
    } else child.kill()
    if (this.process === child) this.process = undefined
  }

  async status() {
    const tags = await localJson<{ models: { name: string; digest: string; size: number; remote_host?: string; remote_model?: string }[] }>(MODEL_ENDPOINT, '/api/tags')
    const model = tags.models.find(item => item.name === MODEL)
    if (model?.remote_host || model?.remote_model) throw new Error('检测到远程模型映射，已拒绝用于本地推理')
    if (model && model.digest !== modelConfig.language.digest) throw new Error('模型摘要与已验证版本不一致，请完成版本验证后再更新配置')
    return { ready: Boolean(model), model }
  }

  async unload() { await localJson(MODEL_ENDPOINT, '/api/generate', { model: MODEL, keep_alive: 0 }, undefined, 60000) }
}
