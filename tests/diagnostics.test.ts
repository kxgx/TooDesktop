import { afterEach, describe, expect, it, vi } from 'vitest'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { Store } from '../packages/core/store.ts'
import { DiagnosticLog } from '../packages/core/diagnostics.ts'
import { defaultSettings, type Snapshot } from '../packages/contracts/index.ts'

const roots: string[] = []
afterEach(() => { for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true }) })

function snapshot(): Snapshot {
  const root=mkdtempSync(join(tmpdir(),'too-diagnostic-state-'));roots.push(root);const store=new Store(root),desktop=store.desktopState();store.close()
  return { desktop, assets: [], drafts: [], published: [], settings: structuredClone(defaultSettings), displays: [{ id: '1', index: 1, name: '显示器 1', primary: true, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 }], event: { phase: 'idle' }, health: [{ id: 'native', label: '桌面交互', status: 'ready', detail: '原生运行器已连接' }, { id: 'lively', label: '壁纸引擎', status: 'error', detail: '壁纸引擎启动超时' }], wallpaperStatus: '壁纸引擎启动超时', apiPort: 12345, generationProjects: [], generationJobs: [], h3Runtime: { status: 'missing', label: '未安装 H3 生成包', detail: '未安装', endpoint: 'http://127.0.0.1:8188', packages: [] } }
}

describe('copyable diagnostics', () => {
  it('persists app failures, includes the latest Lively log, and redacts local secrets', () => {
    const root = mkdtempSync(join(tmpdir(), 'too-diagnostics-')); roots.push(root)
    const profile = join(root, 'lively'), logs = join(profile, 'logs'); mkdirSync(logs, { recursive: true })
    const secret = 'a'.repeat(64)
    writeFileSync(join(logs, '20260904_120000.txt'), `Lively pipe timeout at ${root} Authorization: Bearer ${secret}`)
    const diagnostic = new DiagnosticLog(join(root, 'data'), '0.4.0', profile, [root])
    const alternatePath = root.toUpperCase().replaceAll('\\', '/')
    diagnostic.record('error', 'lively', '壁纸引擎启动失败', { stage: 'wait-grpc', token: secret, path: root, alternatePath })
    const writeText = vi.fn(), report = diagnostic.copyReport(snapshot(), { windows: '10.0.19045', architecture: 'x64' }, writeText)
    expect(report).toContain('TooDesktop 诊断报告')
    expect(report).toContain('壁纸引擎启动超时')
    expect(report).toContain('wait-grpc')
    expect(report).toContain('Lively pipe timeout')
    expect(report).toContain('未安装 H3 生成包')
    expect(report).toContain('ComfyUI 最新日志')
    expect(report).toContain('%APP_PATH_1%')
    expect(report).not.toContain(secret)
    expect(report).not.toContain(root)
    expect(report).not.toContain(alternatePath)
    expect(readFileSync(diagnostic.reportPath, 'utf8')).toBe(report)
    expect(writeText).toHaveBeenCalledWith(report)
  })

  it('keeps logging usable when optional details contain Error objects', () => {
    const root = mkdtempSync(join(tmpdir(), 'too-diagnostics-')); roots.push(root)
    const diagnostic = new DiagnosticLog(root, '0.4.0', join(root, 'lively'))
    expect(() => diagnostic.record('error', 'command', '操作执行失败', { error: new Error('engine failed') })).not.toThrow()
    expect(readFileSync(diagnostic.logPath, 'utf8')).toContain('engine failed')
  })
})
