import { createHash } from 'node:crypto'
import { createReadStream, existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, resolve, sep } from 'node:path'
import extractZip from 'extract-zip'
import { windowsTarget, peArchitecture } from './windows-target.mjs'
import {checkBuiltinContent} from './check-builtin-content.mjs'
import {checkRpsContent} from './check-rps-content.mjs'

const root = resolve(import.meta.dirname, '..')
const releaseDir = resolve(root, 'release')
const target = windowsTarget()
const verifyDir = resolve(root, '.data/build', 'portable-verify-' + target.arch)
const { version } = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'))
const archiveName = `TooDesktop-Portable-${version}-${target.arch}.zip`
const checksumName = target.arch === 'arm64' ? 'SHA256SUMS-arm64.txt' : 'SHA256SUMS.txt'
const archivePath = resolve(releaseDir, archiveName)
function assertVerifyDirectory() {
  const workspace = realpathSync(root)
  const parent = realpathSync(resolve(verifyDir, '..'))
  if (!parent.toLowerCase().startsWith((workspace + sep).toLowerCase())) throw Error('校验目录必须位于当前工作区内。')
  if (existsSync(verifyDir) && (lstatSync(verifyDir).isSymbolicLink() || realpathSync(verifyDir).toLowerCase() !== verifyDir.toLowerCase())) throw Error('拒绝清理重定向的校验目录。')
}

if (!existsSync(archivePath) || statSync(archivePath).size === 0) throw new Error(`发行产物缺失：${archiveName}`)
async function fileHash(path) {
  const hash = createHash('sha256')
  for await (const bytes of createReadStream(path)) hash.update(bytes)
  return hash.digest('hex')
}
assertVerifyDirectory()
rmSync(verifyDir, { recursive: true, force: true })
mkdirSync(verifyDir, { recursive: true })
try {
  await extractZip(archivePath, { dir: verifyDir })
  for (const relative of ['resources/agent/agent-host.js', 'resources/agent/node_modules/@earendil-works/pi-coding-agent/package.json', 'resources/node/node.exe', 'resources/node/LICENSE.txt', 'resources/licenses/Matter-MIT.txt', 'resources/licenses/Pi-MIT.txt', 'resources/licenses/react-markdown-MIT.txt']) {
    if (!existsSync(resolve(verifyDir, relative))) throw new Error(`助手免安装依赖缺失：${relative}`)
  }
  for (const relative of ['TooDesktop.exe', '使用说明.txt', 'resources/app.asar', 'resources/native/too-desktop-runtime.exe', 'resources/native/libunwind.dll', 'resources/too-core/too-core.exe', 'resources/lively/Lively.exe', 'resources/dotnet/host/fxr/9.0.19/hostfxr.dll', 'resources/dotnet/shared/Microsoft.NETCore.App/9.0.19/coreclr.dll', 'resources/dotnet/shared/Microsoft.WindowsDesktop.App/9.0.19/PresentationFramework.dll', 'resources/dotnet/LICENSE.txt', 'resources/dotnet/ThirdPartyNotices.txt', 'resources/licenses/Lively-GPL-3.0.txt', 'resources/licenses/extract-zip-BSD-2-Clause.txt', 'resources/licenses/React-Flow-MIT.txt', 'resources/licenses/Noto-Sans-SC-OFL.txt', 'resources/licenses/MiniMax-H3-COMMUNITY-LICENSE.txt', 'resources/licenses/sevenz-rust2-Apache-2.0.txt', 'resources/generation-packages/minimax-h3-native/package.json', 'resources/generation-packages/minimax-h3-native/workflows/fl2va.json', 'resources/generation-packages/minimax-h3-native/workflows/ref2va.json', 'resources/licenses/bge-small-zh-v1.5-MIT.txt', 'resources/character-studio/room.jpg']) {
    const path = resolve(verifyDir, relative)
    if (!existsSync(path) || !statSync(path).isFile()) throw new Error(`免安装包内容缺失：${relative}`)
  }
  // 可选组件（不开源素材 / 手工放置的增强模型）：存在则正常打包，缺失仅提示功能降级，不判失败。
  for (const relative of ['resources/characters/outfits/collection-v3/original4k-cover.png', 'resources/voice/bundled-models/embed/bge-small-zh-v1.5-f16.gguf']) {
    if (!existsSync(resolve(verifyDir, relative))) console.log(`可选未提供（可选功能降级）：${relative}`)
  }
  const nativeFile=`native/desktop-runtime/target/${target.nativeTriple}/release/too-desktop-runtime.exe`;
  const nativeHash=path=>createHash('sha256').update(readFileSync(path)).digest('hex');
  if(nativeHash(resolve(verifyDir,'resources/native/too-desktop-runtime.exe'))!==nativeHash(resolve(root,nativeFile)))throw new Error('免安装包原生程序与当前构建不一致；请移除本次中间ZIP后重新打包，避免复用旧压缩缓存。');
  for (const file of ['TooDesktop.exe', 'resources/native/too-desktop-runtime.exe', 'resources/native/libunwind.dll', 'resources/too-core/too-core.exe', 'resources/node/node.exe', 'resources/voice-engine/too-voice.exe', 'resources/llama/llama-server.exe']) {
    if (peArchitecture(readFileSync(resolve(verifyDir, file))) !== target.arch) throw Error('免安装包组件架构错误：' + file)
  }
  // R060 本地生图: the x64 package carries stable-diffusion.cpp (ARM64 has none).
  if (target.arch === 'x64') for (const file of ['resources/sdcpp/sd-cli.exe', 'resources/sdcpp/stable-diffusion.dll']) {
    if (!existsSync(resolve(verifyDir, file)) || peArchitecture(readFileSync(resolve(verifyDir, file))) !== 'x64') throw Error('本地生图组件缺失或架构错误：' + file)
  }
  if (target.arch === 'arm64') {
    for (const file of ['resources/agent/node_modules/@mariozechner/clipboard-win32-arm64-msvc/clipboard.win32-arm64-msvc.node']) {
      if (!existsSync(resolve(verifyDir, file)) || peArchitecture(readFileSync(resolve(verifyDir, file))) !== 'arm64') throw Error('ARM64原生依赖缺失或架构错误：' + file)
    }
    for (const name of ['LLVM-Libunwind-LICENSE.txt', 'Rust-Compiler-Runtime-COPYRIGHT.txt', 'Rust-Compiler-Runtime-Apache-2.0.txt', 'Rust-Compiler-Runtime-MIT.txt']) {
      if (!existsSync(resolve(verifyDir, 'resources/licenses', name))) throw Error('ARM64运行时许可缺失：' + name)
    }
  }
  if (existsSync(resolve(verifyDir, 'data'))) throw new Error('免安装包不得携带 data 目录。')
  const packed = dir => { try { const c = JSON.parse(readFileSync(resolve(verifyDir, dir, 'catalog.json'), 'utf8')); const f = (c.media || [])[0]?.file; return !!f && existsSync(resolve(verifyDir, dir, f)) } catch { return false } }
  if (packed('resources/builtin-events')) checkBuiltinContent(resolve(verifyDir,'resources/builtin-events'),resolve(verifyDir,'resources/music'))
  if (packed('resources/rps-game')) checkRpsContent(resolve(verifyDir,'resources/rps-game'))
} finally {
  assertVerifyDirectory()
  rmSync(verifyDir, { recursive: true, force: true })
}

const names = [archiveName]
const checksums = await Promise.all(names.map(async name => `${await fileHash(resolve(releaseDir, name))}  ${basename(name)}`))
writeFileSync(resolve(releaseDir, checksumName), `${checksums.join('\n')}\n`, 'utf8')

console.log(`TooDesktop ${version} 免安装发行产物完整`)
for (const name of [...names, checksumName]) console.log(`- ${name}`)
