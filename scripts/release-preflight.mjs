import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { createHash } from 'node:crypto'
import { windowsTarget, peArchitecture } from './windows-target.mjs'
import {checkBuiltinContent} from './check-builtin-content.mjs'
import {checkRpsContent} from './check-rps-content.mjs'

const root = resolve(import.meta.dirname, '..')
const target = windowsTarget()
const publishing = process.argv.includes('--publish')
// 图零零's videos are an optional asset pack (not in the open-source repository); check them only when present.
const firstMedia = dir => { try { const c = JSON.parse(readFileSync(resolve(root, dir, 'catalog.json'), 'utf8')); const f = (c.media || [])[0]?.file; return !!f && existsSync(resolve(root, dir, f)) } catch { return false } }
if (firstMedia('resources/builtin-events')) checkBuiltinContent(resolve(root,'resources/builtin-events'),resolve(root,'resources/music'))
else console.log('未放入图零零的内置视频：免安装包不含内置演出、音乐和日常视频')
if (firstMedia('resources/rps-game')) checkRpsContent(resolve(root,'resources/rps-game'))
if (readdirSync(resolve(root, 'resources/tuling-chat')).some(file => /\.mp4$/i.test(file))) checkTulingChat(resolve(root, 'resources/tuling-chat'))
const required = [
  'out/main/index.js',
  '.data/build/agent/agent-host.js',
  '.data/build/agent/node_modules/@earendil-works/pi-coding-agent/package.json',
  '.runtime/node/node.exe',
  '.runtime/node/LICENSE.txt',
  'resources/licenses/Pi-MIT.txt',
  'resources/licenses/Matter-MIT.txt',
  'resources/licenses/react-markdown-MIT.txt',
  'out/preload/index.cjs',
  'out/renderer/index.html',
  'resources/branding/TooDesktop.ico',
  'resources/licenses/Lively-GPL-3.0.txt',
  'resources/licenses/extract-zip-BSD-2-Clause.txt',
  'resources/licenses/React-Flow-MIT.txt', 'resources/licenses/Noto-Sans-SC-OFL.txt',
  'resources/licenses/MiniMax-H3-COMMUNITY-LICENSE.txt',
  'resources/licenses/sevenz-rust2-Apache-2.0.txt',
  'resources/licenses/THIRD-PARTY-NOTICES.txt',
  'resources/generation-packages/minimax-h3-native/package.json',
  'resources/generation-packages/minimax-h3-native/workflows/fl2va.json',
  'resources/generation-packages/minimax-h3-native/workflows/ref2va.json',
  'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe',
  'native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/libunwind.dll',
  '.runtime/lively/Lively.exe',
  '.runtime/dotnet/host/fxr/9.0.19/hostfxr.dll',
  '.runtime/dotnet/shared/Microsoft.NETCore.App/9.0.19/coreclr.dll',
  '.runtime/dotnet/shared/Microsoft.WindowsDesktop.App/9.0.19/PresentationFramework.dll',
  '.runtime/dotnet/LICENSE.txt',
  '.runtime/dotnet/ThirdPartyNotices.txt',
  // Tiny speech models shipped with the app (see resources/voice/bundled-models/README.md).
  'resources/voice/bundled-models/vad/silero_vad.onnx',
  'resources/voice/bundled-models/wake/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx',
  'resources/voice/bundled-models/wake/decoder-epoch-12-avg-2-chunk-16-left-64.onnx',
  'resources/voice/bundled-models/wake/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx',
  'resources/voice/bundled-models/wake/tokens.txt',
  // R040 / user 11-21 「B 打进安装包」: the embedding model is an optional enhancement (see the optional list
  // below); its license file ships regardless.
  'resources/licenses/bge-small-zh-v1.5-MIT.txt',
  // R027 第四期: the empty room the 聊天形象 template draws her into.
  'resources/character-studio/room.jpg',
  // too-core（底层核心）：打包后位于 resources/too-core/too-core.exe（electron-builder 映射自构建产物）。
  'resources/too-core/too-core.exe'
].map(path => path.replace('.data/build/agent/', target.agentDirectory + '/').replace('.runtime/node/', target.nodeDirectory + '/').replace('target/x86_64-pc-windows-gnullvm/', 'target/' + target.nativeTriple + '/').replace('resources/too-core/', 'native/too-core/target/release/'))

const missing = required.filter(path => !existsSync(resolve(root, path)))
if (target.arch === 'arm64') for (const name of ['LLVM-Libunwind-LICENSE.txt', 'Rust-Compiler-Runtime-COPYRIGHT.txt', 'Rust-Compiler-Runtime-Apache-2.0.txt', 'Rust-Compiler-Runtime-MIT.txt']) {
  if (!existsSync(resolve(root, 'resources/licenses', name))) missing.push('resources/licenses/' + name)
}
if (missing.length) throw new Error(`发行资源不完整：\n${missing.map(path => `- ${path}`).join('\n')}`)
for (const path of [target.nodeDirectory + '/node.exe', `native/desktop-runtime/target/${target.nativeTriple}/release/too-desktop-runtime.exe`, `native/desktop-runtime/target/${target.nativeTriple}/release/libunwind.dll`, 'native/too-core/target/release/too-core.exe']) {
  if (peArchitecture(readFileSync(resolve(root, path))) !== target.arch) throw Error('发行组件架构不匹配：' + path)
}
// 可选组件（不开源素材 / 手工放置的增强模型）：存在则随包，缺失仅提示功能降级，不判失败。
const optional = [
  // D014: 图零零's default-skin picture（不开源素材，随资产包提供）。
  'resources/characters/outfits/collection-v3/original4k-cover.png',
  // R040: the memory's embedding model（手工转换的可选记忆检索增强）。
  'resources/voice/bundled-models/embed/bge-small-zh-v1.5-f16.gguf'
]
for (const path of optional) if (!existsSync(resolve(root, path))) console.log(`可选未提供（可选功能降级）：${path}`)

const packageInfo = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'))
console.log(`TooDesktop ${packageInfo.version} 发行检查通过`)
console.log(`模式：${publishing ? '公开免安装包' : '测试免安装包'}`)
console.log(`签名：${process.env.WIN_CSC_LINK || process.env.CSC_LINK ? '使用已提供的证书' : '未签名免安装发行'}`)

// R027 发版: the chat clips are not in git (resources/**/*.mp4) and compact-release packs the whole folder, so a
// clip missing from the packing checkout ships a broken chat stage and a leftover one ships dead weight.
function checkTulingChat(dir) {
  const used = new Set()
  const walk = v => { if (Array.isArray(v)) v.forEach(walk); else if (v && typeof v === 'object') for (const [k, x] of Object.entries(v)) if (k === 'file' && typeof x === 'string') used.add(x); else walk(x) }
  walk(JSON.parse(readFileSync(resolve(dir, 'clips.json'), 'utf8')))
  const missing = [...used].filter(file => !existsSync(resolve(dir, file)))
  const extra = readdirSync(dir).filter(file => /\.mp4$/i.test(file) && !used.has(file))
  if (missing.length) throw new Error(`图零零聊天视频缺失（clips.json 用到，resources/tuling-chat 里没有）：\n${missing.map(f => `- ${f}`).join('\n')}`)
  if (extra.length) throw new Error(`resources/tuling-chat 里有 clips.json 没用到的视频，会白白打进包里：\n${extra.map(f => `- ${f}`).join('\n')}`)
}
