import { createRequire } from 'node:module'
import { mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { spawn } from 'node:child_process'
const require = createRequire(import.meta.url), { build } = createRequire(require.resolve('vite'))('esbuild')
const root = resolve(import.meta.dirname, '..'), data = join(root, '.data', 'browser-iq4-check-' + Date.now()), entry = join(data, 'check.mjs')
mkdirSync(data, { recursive: true })
await build({ entryPoints: [join(root, 'scripts/browser-iq4-check.ts')], outfile: entry, bundle: true, platform: 'node', format: 'esm', packages: 'external' })
const child = spawn(join(root, 'node_modules/electron/dist/electron.exe'), [entry], { cwd: root, windowsHide: true, env: { ...process.env, TOO_BROWSER_CHECK_DATA: data }, stdio: 'inherit' })
const code = await new Promise(resolve => child.once('exit', resolve))
if (code !== 0) throw Error('Browser IQ4 check failed: ' + code)
