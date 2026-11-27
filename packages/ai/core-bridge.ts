import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { totalmem } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import type { DownloadProgress } from './download.ts'
import type { Hardware } from './hardware.ts'
import type { ImportProgress, ImportResult } from './model-import.ts'

/**
 * too-core (native/too-core/README.md), the Rust core for downloads, extraction, model imports and hardware
 * detection. One subcommand per call: NDJSON progress lines `{"progress":{…}}`, then one result line
 * `{"ok":true,…}` / `{"ok":false,"error":{code,message}}`. error.message is already plain Chinese and is thrown
 * as-is; AbortSignal kills the child.
 */

type CoreMessage = { progress?: Record<string, unknown>; ok?: boolean; data?: unknown; error?: { code: string; message: string } }
type CoreCommand = { exe: string; prefix: string[] }
let override: CoreCommand | undefined

/** Where the core binary lives: dev `native/too-core/target/release`, packaged `resources/too-core` (extraResources). */
export function setCoreCommand(exe: string, prefix: string[] = []) { override = { exe, prefix } }

function coreCommand(): CoreCommand {
  if (override) return override
  const root = join(dirname(fileURLToPath(import.meta.url)), '../..')
  const resources = (process as { resourcesPath?: string }).resourcesPath
  const shipped = resources ? join(resources, 'too-core', 'too-core.exe') : ''
  return { exe: shipped && existsSync(shipped) ? shipped : join(root, 'native/too-core/target/release/too-core.exe'), prefix: [] }
}

function runCore(op: string, args: string[], progress: (value: Record<string, unknown>) => void, signal?: AbortSignal): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const { exe, prefix } = coreCommand()
    const child = spawn(exe, [...prefix, op, ...args], { windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] })
    let result: CoreMessage | undefined
    const lines = createInterface({ input: child.stdout })
    lines.on('line', line => {
      let message: CoreMessage
      try { message = JSON.parse(line) } catch { return }
      if (message.progress) progress(message.progress)
      else if (message.ok !== undefined) result = message
    })
    const kill = () => child.kill()
    if (signal?.aborted) child.kill()
    else signal?.addEventListener('abort', kill, { once: true })
    const settle = (error?: Error, value?: unknown) => { signal?.removeEventListener('abort', kill); error ? reject(error) : resolve(value) }
    child.once('error', () => settle(Error('缺少底层核心组件，请重新安装应用后再试')))
    child.once('close', () => {
      if (signal?.aborted) return settle(signal.reason instanceof Error ? signal.reason : Error('操作已取消'))
      if (result?.ok) return settle(undefined, result.data)
      if (result?.error) return settle(Object.assign(Error(result.error.message || '操作没有完成，请重试'), { code: result.error.code }))
      settle(Error('底层核心没有返回结果，请重新安装应用后再试'))
    })
  })
}

/** Pinned download with resume and verification; the phases keep downloadExact's DownloadProgress meaning. */
export async function coreDownload(item: { urls: string[]; bytes: number; sha256: string; name?: string }, target: string, onProgress: (value: DownloadProgress) => void, signal?: AbortSignal, options: { proxy?: string; timeoutSecs?: number; idleTimeoutSecs?: number; attempts?: number } = {}): Promise<void> {
  const file = item.name || basename(target), source = item.urls[0] ? new URL(item.urls[0]).hostname : ''
  const report = (phase: DownloadProgress['phase'], completedBytes: number, bytesPerSecond: number) => onProgress({ phase, file, source, attempt: 1, completedBytes, totalBytes: item.bytes, bytesPerSecond })
  report('connecting', 0, 0)
  const proxy = options.proxy ?? process.env.HTTPS_PROXY ?? process.env.HTTP_PROXY
  const args = ['--out', target, '--bytes', String(item.bytes), '--sha256', item.sha256, ...item.urls.flatMap(url => ['--url', url]),
    ...(proxy ? ['--proxy', proxy] : []),
    ...(options.timeoutSecs === undefined ? [] : ['--timeout-secs', String(options.timeoutSecs)]),
    ...(options.idleTimeoutSecs === undefined ? [] : ['--idle-timeout-secs', String(options.idleTimeoutSecs)]),
    ...(options.attempts === undefined ? [] : ['--attempts', String(options.attempts)])]
  await runCore('download', args, p => report(p.phase === 'downloading' ? 'downloading' : p.phase === 'moving' ? 'moving' : 'verifying', Number(p.completedBytes ?? 0), Number(p.bytesPerSecond ?? 0)), signal)
}

/** Safe archive extraction (the import paths' extract callback, replacing the voice engine's extract). */
export async function coreExtract(archive: string, into: string): Promise<void> {
  await runCore('extract', ['--archive', archive, '--into', into], () => {})
}

/** Classify and place model files or archives under modelsDir, like importModels does for a dragged-in file. */
export async function coreImport(paths: string[], modelsDir: string, onProgress: (value: ImportProgress) => void = () => {}): Promise<ImportResult> {
  const args = ['--models', modelsDir, ...paths.flatMap(path => ['--file', path])]
  const data = await runCore('import', args, p => onProgress({ name: String(p.name ?? ''), stage: String(p.stage ?? ''), progress: Number(p.progress ?? 0) })) as ImportResult | undefined
  return { imported: data?.imported ?? [], skipped: data?.skipped ?? [] }
}

/** DXGI GPU pick and memory sizes; llamaServer (when given) only adds llamaDevices for cross-reference. */
export async function coreHardware(llamaServer?: string): Promise<Hardware> {
  const data = await runCore('hardware', llamaServer ? ['--llama-server', llamaServer] : [], () => {}) as Hardware | undefined
  return { ...data, ramGb: data?.ramGb ?? Math.round(totalmem() / 1024 ** 3) }
}
