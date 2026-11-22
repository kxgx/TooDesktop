import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url)), data = join(root, '.data', `generation-check-${Date.now()}`)
if (!existsSync(join(root, 'out', 'main', 'index.js'))) throw new Error('请先运行 pnpm build')
mkdirSync(data, { recursive: true })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--generation-check'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: data }, stdio: 'inherit' })
const timer = setTimeout(() => { child.kill(); console.error('Generation UI check timeout'); process.exitCode = 1 }, 90000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw new Error(`Electron exited: ${code}`)
const report = JSON.parse(readFileSync(join(data, 'generation-result.json'), 'utf8'))
if (!report.checks.includes('autosave persistence')) throw new Error('Generation UI check did not complete')
console.log(`H3 canvas UI check passed. Evidence: ${data}`)
