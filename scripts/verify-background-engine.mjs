import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { readFile, writeFile, mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { LivelyBackend } from '../packages/integrations/lively.ts'
import { launchLively, livelyProcess, waitLivelyReady, isAlive } from '../packages/integrations/lively-process.ts'

const root = fileURLToPath(new URL('../', import.meta.url)), evidence = join(root, '.data/evidence/background-engine')
const executable = join(root, '.runtime/lively/Lively.exe'), dotnet = join(root, '.runtime/dotnet'), profile = join(process.env.LOCALAPPDATA, 'Lively Wallpaper')
const exec = promisify(execFile), delay = ms => new Promise(r => setTimeout(r, ms))
const inspect = async () => JSON.parse((await exec('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', join(root, 'scripts/inspect-lively-ui.ps1')], { windowsHide: true, timeout: 10000 })).stdout.replace(/^\uFEFF/, ''))
await mkdir(evidence, { recursive: true })
const result = { at: new Date().toISOString(), checks: [] }, backend = new LivelyBackend(executable, evidence, profile, undefined, undefined, dotnet)
try {
  // Optional first-migration positive control: the original tray must be detectable.
  const before = JSON.parse((await readFile(join(profile, 'Settings.json'), 'utf8')).replace(/^\uFEFF/, ''))
  if (before.SysTrayIcon && process.argv.includes('--migration')) {
    assert.equal(await livelyProcess(executable), undefined, 'Exit TooDesktop before verifying the engine')
    const baseline = await launchLively(executable, dotnet); await waitLivelyReady(baseline.pid); await delay(1000)
    result.baseline = await inspect()
    assert.equal(result.baseline.registeredEngineIcons.length, 1, 'Tray inspection must detect the original icon')
    console.log('Original Lively tray detected (positive control).')
  }
  await Promise.all([backend.ensure(), backend.ensure()])
  await delay(500)
  result.background = await inspect()
  const engines = result.background.processes.filter(p => p.Name === 'Lively.exe')
  assert.equal(engines.length, 1)
  assert.equal(result.background.processes.filter(p => p.Name === 'Lively.UI.WinUI.exe').length, 0)
  assert.equal(result.background.visibleEngineWindows.length, 0)
  assert.equal(result.background.registeredEngineIcons.length, 0)
  const settings = JSON.parse(await readFile(join(profile, 'Settings.json'), 'utf8'))
  assert.equal(settings.SysTrayIcon, false); assert.equal(settings.Startup, false); assert.equal(settings.IsFirstRun, false)
  assert.equal(settings.WallpaperDir, before.WallpaperDir)
  result.checks.push('one engine for concurrent startup; no UI process, visible window or registered tray icon; unrelated library retained')
  await backend.apply({layout:'per',fit:'cover',monitors:[1],targets:[{path:join(root, 'resources/samples', '\u6d6e\u5149\u6d41\u52a8 \u00b7 \u52a8\u6001\u6837\u4f8b.webm'),monitor:1}]})
  await backend.settings(false, 0)
  await backend.capture(join(evidence, 'background-wallpaper.jpg')); await delay(500)
  result.checks.push('actual video wallpaper produced a new engine frame')
  await backend.stop()
  assert.ok(isAlive(engines[0].ProcessId), 'Stopping wallpaper should keep the owned engine available')
  result.checks.push('stopping wallpaper keeps the backend available')
} catch (error) { result.error = String(error); throw error }
finally {
  try {
    await backend.close(); await delay(500)
    result.afterClose = await inspect()
    assert.equal(result.afterClose.processes.length, 0, 'Owned engine helpers must exit as well')
    result.checks.push('engine and its watchdog exit on close')
  } finally { await writeFile(join(evidence, 'result.json'), JSON.stringify(result, null, 2)) }
}
console.log(result.checks.join('\n'))
