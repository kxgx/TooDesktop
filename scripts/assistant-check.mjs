import { spawn } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { resolve, join } from 'node:path'
const root = resolve(import.meta.dirname, '..'), data = join(root, '.data', `assistant-check-${Date.now()}`)
mkdirSync(data, { recursive: true })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--assistant-check'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: data }, stdio: 'inherit' })
const timer = setTimeout(() => { child.kill(); console.error('Assistant UI check timeout') }, 150000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw new Error(`Electron exited: ${code}`)
const report = JSON.parse(readFileSync(join(data, 'assistant-result.json'), 'utf8'))
if (report.checks.length < 5) throw new Error('助手验证不完整')
console.log(`助手界面验证通过。证据：${data}`)
