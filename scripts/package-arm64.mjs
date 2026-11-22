import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { spawnSync } from 'node:child_process'
import YAML from 'yaml'
const root = resolve(import.meta.dirname, '..'), pnpm = process.env.npm_execpath
if (!pnpm) throw Error('Run through pnpm package:arm64')
function run(executable, args) {
  const result = spawnSync(executable, args, { cwd: root, env: process.env, stdio: 'inherit', windowsHide: true })
  if (result.status !== 0) throw Error('ARM64 build failed: ' + args.join(' '))
}
const task = (name, ...args) => run(process.execPath, [pnpm, 'run', name, ...args])
if (JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).devDependencies.electron !== '44.1.1') throw Error('Update the pinned ARM64 Electron distribution before changing Electron version')
run('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts/prepare-electron-arm64.ps1'])
run('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts/native.ps1', 'build', '-Architecture', 'arm64'])
// 图零零 voice/video chat: native ARM64 voice engine and llama.cpp (Vulkan) for the local models.
run(process.execPath, ['scripts/voice-build.mjs', '--arch=arm64'])
run(process.execPath, ['scripts/prepare-llama-arm64.mjs'])
task('agent:prepare', '--arch=arm64')
task('build')
run(process.execPath, ['scripts/compact-release.mjs'])
task('agent:stage', '--arch=arm64')
task('agent:stage', '--arch=arm64', '--app')
run(process.execPath, ['scripts/release-preflight.mjs', '--arch=arm64'])
const config = YAML.parse(readFileSync(join(root, 'electron-builder.yml'), 'utf8'))
config.directories.app = '.data/build/app-arm64'
config.npmRebuild = false
config.electronDist = '.tools/setup/electron-v44.1.1-win32-arm64.zip'
config.win.target = [{ target: 'zip', arch: ['arm64'] }]
config.extraResources = config.extraResources.map(item => ({ ...item, from: item.from
  .replace('.data/build/agent', '.data/build/agent-arm64')
  .replace('.runtime/node', '.runtime/node-arm64')
  .replace('target/x86_64-pc-windows-gnullvm', 'target/aarch64-pc-windows-gnullvm')
  .replace('native/voice-engine/bin/publish/win-x64', 'native/voice-engine/bin/publish/win-arm64')
  .replace(/^\.runtime\/llama$/, '.runtime/llama-arm64') }))
  // R060: stable-diffusion.cpp has no Windows ARM64 build; 本地生图 says so on ARM64 PCs.
  .filter(item => item.from !== '.runtime/sdcpp')
mkdirSync(join(root, '.data/build'), { recursive: true })
const path = join(root, '.data/build/electron-builder-arm64.yml')
writeFileSync(path, YAML.stringify(config))
run(process.execPath, ['node_modules/electron-builder/out/cli/cli.js', '--config', path, '--win', '--arm64', ...(process.argv.includes('--dir') ? ['--dir'] : []), '--publish', 'never'])
if (!process.argv.includes('--dir')) run(process.execPath, ['scripts/verify-release.mjs', '--arch=arm64'])
