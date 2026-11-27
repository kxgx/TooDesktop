import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync, realpathSync, lstatSync, rmSync } from 'node:fs'
import { resolve, join, dirname } from 'node:path'
import { spawnSync } from 'node:child_process'
import YAML from 'yaml'
import { windowsTarget } from './windows-target.mjs'
const target = windowsTarget(), appStage = process.argv.includes('--app'), root = resolve(import.meta.dirname, '..'), buildRoot = join(root, '.data/build'), stage = join(root, appStage ? target.appDirectory : target.agentDirectory)
const pnpm = process.env.npm_execpath
if (!pnpm) throw new Error('请通过 pnpm agent:stage 运行')
mkdirSync(buildRoot, { recursive: true })
if (existsSync(stage)) {
  if (lstatSync(stage).isSymbolicLink() || realpathSync(stage) !== resolve(stage) || dirname(resolve(stage)) !== realpathSync(buildRoot)) throw new Error('构建目录不是预期的本地目录')
  console.log(`重建已核对的临时载荷目录：${stage}`)
  rmSync(stage, { recursive: true })
}
mkdirSync(stage)
cpSync(join(root, appStage ? 'package.json' : 'packages/agent/package.json'), join(stage, 'package.json'))
// Derive a standalone importer from the committed workspace lock. Keep exact
// transitive snapshots/integrities; never resolve a fresh unpinned dependency tree.
const lock = YAML.parse(readFileSync(join(root, 'pnpm-lock.yaml'), 'utf8'))
const workspace = YAML.parse(readFileSync(join(root, 'pnpm-workspace.yaml'), 'utf8'))
lock.importers = { '.': lock.importers[appStage ? '.' : 'packages/agent'] }
writeFileSync(join(stage, 'pnpm-lock.yaml'), YAML.stringify(lock))
writeFileSync(join(stage, 'pnpm-workspace.yaml'), YAML.stringify({ packages: [], nodeLinker: 'hoisted', overrides: workspace.overrides, patchedDependencies: workspace.patchedDependencies, supportedArchitectures: { os: ['win32'], cpu: [target.arch] } }))
// 锁文件带 overrides/patchedDependencies 时，补丁文件必须一并随附，冻结安装才能应用。
if (workspace.patchedDependencies && existsSync(join(root, 'patches'))) cpSync(join(root, 'patches'), join(stage, 'patches'), { recursive: true })
const result = spawnSync(process.execPath, [pnpm, '--dir', stage, 'install', '--prod', '--frozen-lockfile', '--ignore-scripts'], { cwd: stage, windowsHide: true, stdio: 'inherit', env: { ...process.env, CI: 'true' } })
if (result.status !== 0) throw new Error(`助手依赖部署失败（exit=${result.status}, signal=${result.signal || 'none'}）${result.error ? ': '+result.error.message : ''}`)
if (!existsSync(join(root, 'out/main/agent-host.js'))) throw new Error('请先 build')
// Source maps and type declarations are never loaded at runtime; leave them out of the package.
for (const entry of readdirSync(join(stage, 'node_modules'), { recursive: true, withFileTypes: true }))
  if (entry.isFile() && /\.(map|d\.ts|d\.mts|d\.cts)$/.test(entry.name)) rmSync(join(entry.parentPath, entry.name))
cpSync(join(root, appStage ? 'out' : 'out/main'), appStage ? join(stage, 'out') : stage, { recursive: true })
// The app package leaves pdfjs's optional canvas binding out (electron-builder.yml); the agent needs its clipboard binding.
const nativeDependency = join(stage, 'node_modules', '@mariozechner', `clipboard-win32-${target.arch}-msvc`, `clipboard.win32-${target.arch}-msvc.node`)
if (!appStage && !existsSync(nativeDependency)) throw Error('目标架构原生组件缺失：' + nativeDependency)
console.log('运行依赖已生成至 ' + (appStage ? target.appDirectory : target.agentDirectory))
