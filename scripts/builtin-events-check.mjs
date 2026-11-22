import { spawn } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { resolve, join } from 'node:path'
const root = resolve(import.meta.dirname, '..'), data = join(root, '.data', `builtin-events-check-${Date.now()}`)
mkdirSync(data, { recursive: true })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [root, '--builtin-events-check'], { cwd: root, windowsHide: true, env: { ...process.env, TOO_DATA_DIR: data }, stdio: 'inherit' })
// Ninety-one real imports and independent first/tail decoding, without native actions.
const timer = setTimeout(() => { child.kill(); console.error('Builtin event check timed out') }, 480000)
const code = await new Promise(resolve => child.once('exit', resolve)); clearTimeout(timer)
if (code !== 0) throw Error('Builtin event check failed: ' + code)
console.log(readFileSync(join(data, 'builtin-events-result.json'), 'utf8')); console.log(data)
