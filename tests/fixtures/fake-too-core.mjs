// A stand-in for too-core.exe (native/too-core/README.md) driven by tests/core-bridge.test.ts etc.
// argv: <behavior JSON> <subcommand> <CLI args…>. Prints progress lines then one result line, like the real core.
import { copyFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
const behavior = JSON.parse(process.argv[2] ?? '{}'), args = process.argv.slice(3), op = args[0]
const flag = name => { const at = args.indexOf('--' + name); return at >= 0 ? args[at + 1] : undefined }
const flags = name => args.flatMap((arg, i) => arg === '--' + name ? [args[i + 1]] : [])
const say = value => process.stdout.write(JSON.stringify(value) + '\n')
if (behavior.argvFile) { mkdirSync(dirname(behavior.argvFile), { recursive: true }); writeFileSync(behavior.argvFile, JSON.stringify(args)) }
if (behavior.noise) process.stdout.write('not json\n{"half":"line"}\n')
if (behavior.partialBytes && flag('out')) { const partial = flag('out') + '.partial'; mkdirSync(dirname(partial), { recursive: true }); writeFileSync(partial, 'x'.repeat(behavior.partialBytes)) }
const content = behavior.outFiles && basename(flag('out') ?? '') in behavior.outFiles ? behavior.outFiles[basename(flag('out'))] : behavior.writeOut
if (content !== undefined && flag('out')) { const out = flag('out'); mkdirSync(dirname(out), { recursive: true }); writeFileSync(out, content) }
const copied = behavior.copyFiles && basename(flag('out') ?? '') in behavior.copyFiles ? behavior.copyFiles[basename(flag('out'))] : undefined
if (copied && flag('out')) { const out = flag('out'); mkdirSync(dirname(out), { recursive: true }); copyFileSync(copied, out) }
for (const [path, text] of Object.entries(behavior.files ?? {})) { const models = flag('models'); if (!models) continue; const target = join(models, path); mkdirSync(dirname(target), { recursive: true }); writeFileSync(target, text) }
for (const progress of behavior.progress ?? []) say({ progress })
const failing = behavior.failUrls?.some(part => flags('url').some(url => url.includes(part)))
if (behavior.hang) setInterval(() => {}, 1000)
else if (behavior.noResult) process.exitCode = 1
else if (behavior.error || failing) { say({ ok: false, op, error: behavior.error ?? behavior.failError ?? { code: 'NETWORK_ERROR', message: '网络断了或太慢，请稍后重试' } }); process.exitCode = 1 }
else {
  const data = behavior.data ?? (op === 'download' ? { path: flag('out'), bytes: (content ?? '').length }
    : op === 'extract' ? { files: [], count: 0 }
    : op === 'import' ? { imported: [], skipped: [] }
    : { gpu: 'Fake GPU', vramGb: 12, ramGb: 32, dedicated: true, source: 'dxgi', llamaDevices: [] })
  say({ ok: true, op, data })
}
