import { spawn, execFileSync, type ChildProcess } from 'node:child_process'
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { basename, dirname } from 'node:path'

/**
 * One bundled llama.cpp server (chat model or 图零零's voice), robust against what happens on real PCs:
 * - several callers want it at once (preheat, greeting, a message, a memory look-back): one start, everyone waits
 *   for it and shares the same server (R043; before, each caller spawned its own and the others were orphaned);
 * - a start that fails or times out ends the process it began, so nothing is left holding GPU memory;
 * - a previous TooDesktop that crashed or was killed leaves its server running (holding the port and GPU memory):
 *   its pid is kept in <log>.pid and that process is ended on the next start, only if it is still llama-server;
 * - another program already uses the preferred port: the next free one is taken;
 * - the server dies later (driver reset, out of memory): the next request starts it again.
 */
export class LlamaProcess {
  private child?: ChildProcess
  /** The start in progress or done: present from the first call until the server stops, fails or is stopped. */
  private starting?: Promise<number>
  port = 0
  constructor(private o: { server: string; log: string; preferredPort: number; label: string; timeoutMs: number; warmup?(port: number): Promise<unknown> }) {}

  /** A server process exists (it may still be loading; start() waits until it answers). */
  get running() { return Boolean(this.child && this.child.exitCode === null && !this.child.killed && this.starting) }

  start(args: string[]) {
    // Starting or started: share it. Only a stopped or failed server is started again.
    if (this.starting) return this.starting
    mkdirSync(dirname(this.o.log), { recursive: true })
    let own: ChildProcess | undefined
    // Declared first: after its first await the body compares itself with this.starting (stop() clears it).
    let attempt!: Promise<number>
    attempt = (async () => {
      reapStale(this.o.log + '.pid', basename(this.o.server))
      const port = await freePort(this.o.preferredPort)
      if (this.starting !== attempt) throw Error(`${this.o.label}已停止`)   // stop() while looking for a port
      this.port = port
      const child = own = this.child = spawn(this.o.server, [...args, '--host', '127.0.0.1', '--port', String(port), '--no-webui'], { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
      try { writeFileSync(this.o.log + '.pid', String(child.pid ?? '')) } catch { /* best effort */ }
      const log = (b: Buffer) => { try { appendFileSync(this.o.log, b) } catch { /* log only */ } }
      child.stdout?.on('data', log); child.stderr?.on('data', log)
      // Set from the child's events (an object, so TypeScript does not narrow it away inside the loop).
      const state: { exit?: { code: number | null; error?: string }; ready: boolean } = { ready: false }
      child.once('error', error => { state.exit = { code: null, error: String(error) }; log(Buffer.from(String(error) + '\n')) })
      // While starting, the loop below reports the exit (and the failed start cleans up); once ready, an exit means
      // the next call starts a new server.
      child.once('exit', code => {
        state.exit ??= { code }
        if (state.ready && this.child === child) { this.child = undefined; this.starting = undefined; try { rmSync(this.o.log + '.pid', { force: true }) } catch { /* ignore */ } }
      })
      const deadline = Date.now() + this.o.timeoutMs
      for (;;) {
        if (this.starting !== attempt) throw Error(`${this.o.label}已停止`)
        if (state.exit) throw Error(`${this.o.label}启动失败：${lastError(this.o.log) || (state.exit.error ? '运行组件无法启动，请重新安装 TooDesktop' : `进程意外退出（代码 ${state.exit.code ?? '无'}），请在运行状态里复制诊断`)}`)
        if (Date.now() > deadline) throw Error(`${this.o.label}启动超时：${Math.round(this.o.timeoutMs / 1000)} 秒内没有加载完，电脑可能太忙或显存不够`)
        try { const r = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(2000) }); if (r.ok) break } catch { /* still loading */ }
        await new Promise(r => setTimeout(r, 500))
      }
      await this.o.warmup?.(port)
      if (this.starting !== attempt) throw Error(`${this.o.label}已停止`)
      if (state.exit) throw Error(`${this.o.label}启动后马上退出了，请在运行状态里复制诊断`)
      state.ready = true
      return port
    })()
    this.starting = attempt
    // A failed start ends the process it began (and only that one) and lets the next call try again.
    attempt.catch(() => {
      own?.kill()
      if (this.child === own) this.child = undefined
      if (this.starting === attempt) { this.starting = undefined; try { rmSync(this.o.log + '.pid', { force: true }) } catch { /* ignore */ } }
    })
    return attempt
  }

  stop() { const child = this.child; this.child = undefined; this.starting = undefined; child?.kill(); try { rmSync(this.o.log + '.pid', { force: true }) } catch { /* ignore */ } }
}

/** End the server a crashed TooDesktop left behind, but only if that pid is still a llama-server. */
function reapStale(pidFile: string, image: string) {
  if (!existsSync(pidFile)) return
  const pid = Number(readFileSync(pidFile, 'utf8').trim())
  rmSync(pidFile, { force: true })
  if (!Number.isInteger(pid) || pid <= 0 || pid === process.pid) return
  try {
    const row = execFileSync('tasklist', ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH'], { windowsHide: true, encoding: 'utf8', timeout: 5000 })
    if (row.toLowerCase().includes(`"${image.toLowerCase()}"`)) process.kill(pid)
  } catch { /* already gone */ }
}

function freePort(preferred: number) {
  const tryPort = (port: number) => new Promise<boolean>(resolve => {
    const s = createServer(); s.once('error', () => resolve(false)); s.listen(port, '127.0.0.1', () => s.close(() => resolve(true)))
  })
  return (async () => { for (let p = preferred; p < preferred + 40; p++) if (await tryPort(p)) return p; throw Error('本机没有可用端口') })()
}

/** The last error line llama.cpp printed, shortened for the user (e.g. out of GPU memory, broken file). */
function lastError(log: string) {
  try {
    const lines = readFileSync(log, 'utf8').split(/\r?\n/).slice(-60).filter(l => / E |error|failed/i.test(l))
    const line = lines.at(-1)?.replace(/\x1b\[[0-9;]*m/g, '').replace(/^[\d.]+\s+E\s+/, '').trim()
    if (!line) return ''
    if (/out of memory|ErrorOutOfDeviceMemory|failed to allocate/i.test(line)) return '显卡或内存不够用，请关闭其他占用显卡的程序后再试'
    if (/failed to (load|open)|gguf/i.test(line)) return '模型文件读不了或不完整，请重新下载'
    return line.slice(0, 120)
  } catch { return '' }
}
