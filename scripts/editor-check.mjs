import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url)), data = join(root, '.data', `editor-check-${Date.now()}`)
const chrome = process.argv.includes('--chrome')
if (!existsSync(join(root, 'out', 'main', 'index.js'))) throw new Error('请先运行 pnpm build')
mkdirSync(data, { recursive: true })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--editor-check'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: data, ...(chrome ? { TOO_EDITOR_CHECK_SCOPE: 'chrome' } : {}) }, stdio: 'inherit' })
const timer = setTimeout(() => { child.kill(); console.error('Editor UI check timeout'); process.exitCode = 1 }, 120000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw new Error(`Electron exited: ${code}`)
if (chrome) {
  const report = JSON.parse(readFileSync(join(data, 'chrome-result.json'), 'utf8'))
  if (report.checks.length !== 36 || !report.themePickerGeometry) throw new Error('Chrome checks did not complete')
  console.log(`Shared title bar check passed: six surfaces, three sizes, two themes. Evidence: ${data}`)
} else {
  const report = JSON.parse(readFileSync(join(data, 'editor-result.json'), 'utf8'))
  const themes = JSON.parse(readFileSync(join(data, 'theme-result.json'), 'utf8'))
  if (!report.checks.includes('autosave') || themes.themeChecks.length !== 2) throw new Error('Editor and theme checks did not complete')
  console.log(`Editor and shared theme UI check passed. Evidence: ${data}`)
}
