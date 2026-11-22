import { spawn } from 'node:child_process'
import { readFileSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
const root = fileURLToPath(new URL('../', import.meta.url)), data = join(root, '.data', `smoke-${Date.now()}`)
mkdirSync(data, { recursive: true })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--smoke'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: data }, stdio: 'inherit' })
const timer = setTimeout(() => { child.kill(); console.error('Electron smoke timeout'); process.exitCode = 1 }, 45000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw new Error(`Electron exited: ${code}`)
const report = JSON.parse(readFileSync(join(data, 'smoke-result.json'), 'utf8'))
if (!report.text.includes('桌面壁纸') || !report.text.includes('演出编辑')) throw new Error('Main UI did not render')
if (report.snapshot.assets.length < 4) throw new Error('Sample media import/decode failed')
console.log(`Electron UI and real media decoding passed. Evidence: ${data}`)
