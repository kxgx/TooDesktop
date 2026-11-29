// 组装新栈（egui/Skia）便携包：TooDesktop-Portable-<version>-x64.zip
//
// 用法（在仓库根）:
//   node scripts/package-egui.mjs [--out dist-egui] [--no-zip] [--no-installer]
//
// 默认在便携 zip 之后构建 Windows 安装器（apps/installer）并产出
//   dist-egui/TooDesktop-Setup-<version>-x64.exe
// 流程：卸载器 exe → 便携 zip 作为 payload → cargo build -p too-desktop-installer --release
//       （TOO_INSTALLER_PAYLOAD / TOO_INSTALLER_UNINSTALLER_EXE）→ 复制为 Setup exe → 校验大小/标记。
// `--no-installer` 可跳过安装器（本地快速打包）。
//
// 可用环境变量覆盖输入（CI 与本地通用）:
//   EGUI_APP_EXE     默认 apps/desktop-egui/target/release/too-desktop-egui.exe
//   TOO_CORE_EXE     默认 native/too-core/target/release/too-core.exe
//   TOO_RUNTIME_EXE  默认 native/desktop-runtime/target/x86_64-pc-windows-msvc/release/too-desktop-runtime.exe
//   TOO_FFMPEG_DIR   可指定 ffmpeg 所在目录（需要 ffmpeg.exe 与 ffprobe.exe）
//
//   原版组件（随包接入，不重新实现）:
//   TOO_AGENT_HOST   默认 out/main/agent-host.js（electron-vite 构建产物）
//   TOO_AGENT_DIR    默认 .data/build/agent（pnpm agent:stage 生成的生产依赖树；含 package.json + node_modules）
//   TOO_NODE_DIR     默认 .runtime/node（Node 可执行文件；node.exe + LICENSE.txt）
//   TOO_VOICE_DIR    默认 native/voice-engine/bin/publish/win-x64（too-voice.exe 所在目录）
//   TOO_DOTNET_DIR   可选：随包的 .NET 运行时目录（默认取 .runtime/dotnet；不存在则不随包，
//                    语音引擎回退系统 .NET 9 运行时）
//
// 不复制仓库根 node_modules：助手只带 Pi 的生产依赖闭包（约 85 MB），Node 只带 node.exe 与许可见下。
import {
  closeSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  readSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { spawnSync } from 'node:child_process'

const root = resolve(import.meta.dirname, '..')
const argOut = process.argv.indexOf('--out')
const outDir = resolve(root, argOut > 0 ? process.argv[argOut + 1] : 'dist-egui')
const noZip = process.argv.includes('--no-zip')
const noInstaller = process.argv.includes('--no-installer')
const version = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).version
const pkgName = `TooDesktop-Portable-${version}-x64`
const pkgDir = join(outDir, pkgName)

// ffmpeg 目录：优先 TOO_FFMPEG_DIR，其次仓库内 resources/ffmpeg；不写死任何本机绝对路径。
const ffmpegDir = (() => {
  const fromEnv = process.env.TOO_FFMPEG_DIR
  if (fromEnv) return fromEnv
  const bundled = join(root, 'resources/ffmpeg')
  if (existsSync(join(bundled, 'ffmpeg.exe')) && existsSync(join(bundled, 'ffprobe.exe'))) return bundled
  return ''
})()

// .NET 运行时：可选输入。仓库开发态的 .runtime/dotnet 由 scripts/download-runtime.ps1 下载；
// 语音引擎按 self-contained 发布（自带 .NET 运行时），不要求目标机安装 .NET。
const dotnetDir = (() => {
  const fromEnv = process.env.TOO_DOTNET_DIR
  if (fromEnv) return fromEnv
  const bundled = join(root, '.runtime/dotnet')
  return existsSync(join(bundled, 'dotnet.exe')) ? bundled : ''
})()

const inputs = {
  app: process.env.EGUI_APP_EXE || join(root, 'apps/desktop-egui/target/release/too-desktop-egui.exe'),
  core: process.env.TOO_CORE_EXE || join(root, 'native/too-core/target/release/too-core.exe'),
  runtime: process.env.TOO_RUNTIME_EXE || join(root, 'native/desktop-runtime/target/x86_64-pc-windows-msvc/release/too-desktop-runtime.exe'),
  ffmpegDir,
  // 原版组件随包接入（Node 助手宿主 + .NET 语音引擎）。
  agentHost: process.env.TOO_AGENT_HOST || join(root, 'out/main/agent-host.js'),
  agentStage: process.env.TOO_AGENT_DIR || join(root, '.data/build/agent'),
  nodeDir: process.env.TOO_NODE_DIR || join(root, '.runtime/node'),
  voiceDir: process.env.TOO_VOICE_DIR || join(root, 'native/voice-engine/bin/publish/win-x64'),
  dotnetDir,
}

const missing = []
const needFile = (path) => {
  if (!existsSync(path)) missing.push(path)
}
const needDir = (path) => {
  if (!existsSync(path)) missing.push(path)
}
needFile(inputs.app)
needFile(inputs.core)
needFile(inputs.runtime)
for (const name of ['ffmpeg.exe', 'ffprobe.exe']) needFile(join(inputs.ffmpegDir, name))
needFile(inputs.agentHost)
needDir(inputs.agentStage)
needFile(join(inputs.agentStage, 'package.json'))
needDir(join(inputs.agentStage, 'node_modules'))
needFile(join(inputs.nodeDir, 'node.exe'))
needFile(join(inputs.nodeDir, 'LICENSE.txt'))
needFile(join(inputs.voiceDir, 'too-voice.exe'))
if (dotnetDir) needFile(join(dotnetDir, 'dotnet.exe'))
if (missing.length) {
  console.error('缺少打包输入:\n  ' + [...new Set(missing)].join('\n  '))
  process.exit(1)
}

// 助手宿主（Pi）的运行时依赖版本：写进清单，便于与上游锁定版本对照。
const agentPackage = JSON.parse(readFileSync(join(inputs.agentStage, 'package.json'), 'utf8'))
const nodeLicense = join(inputs.nodeDir, 'LICENSE.txt')
const nodeVersion = (() => {
  const probe = spawnSync(join(inputs.nodeDir, 'node.exe'), ['--version'], { encoding: 'utf8' })
  return probe.status === 0 ? probe.stdout.trim() : ''
})()
const voiceTfm = (() => {
  try {
    return JSON.parse(readFileSync(join(inputs.voiceDir, 'too-voice.runtimeconfig.json'), 'utf8')).runtimeOptions?.tfm ?? ''
  } catch {
    return ''
  }
})()
const voiceRuntime = (() => {
  try {
    const framework = JSON.parse(readFileSync(join(inputs.voiceDir, 'too-voice.runtimeconfig.json'), 'utf8')).runtimeOptions?.framework
    return framework ? `${framework.name} ${framework.version}` : ''
  } catch {
    return ''
  }
})()

rmSync(pkgDir, { recursive: true, force: true })
mkdirSync(join(pkgDir, 'resources/too-core'), { recursive: true })
mkdirSync(join(pkgDir, 'resources/ffmpeg'), { recursive: true })
mkdirSync(join(pkgDir, 'native'), { recursive: true })
mkdirSync(join(pkgDir, 'docs'), { recursive: true })

const manifest = []
const copy = (from, to, relPath) => {
  mkdirSync(dirname(to), { recursive: true })
  copyFileSync(from, to)
  const bytes = statSync(to).size
  if (relPath) manifest.push({ path: relPath, bytes })
  return bytes
}

// 目录拷贝：只收运行期需要的文件；目录本身在清单里聚合一行（10k 个小文件逐条列出会让清单不可读）。
const copyTree = (fromDir, toDir, relPrefix, options = {}) => {
  const skip = options.skip ?? (() => false)
  let bytes = 0
  let files = 0
  for (const entry of readdirSync(fromDir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue
    const source = join(entry.parentPath, entry.name)
    const rel = relative(fromDir, source)
    if (skip(rel, entry.name)) continue
    const target = join(toDir, rel)
    mkdirSync(dirname(target), { recursive: true })
    copyFileSync(source, target)
    bytes += statSync(target).size
    files += 1
  }
  manifest.push({ path: relPrefix.endsWith('/') ? relPrefix : `${relPrefix}/`, bytes, files })
  return { bytes, files }
}

manifest.push({ path: 'TooDesktop.exe', bytes: copy(inputs.app, join(pkgDir, 'TooDesktop.exe')) })
manifest.push({ path: 'resources/too-core/too-core.exe', bytes: copy(inputs.core, join(pkgDir, 'resources/too-core/too-core.exe')) })
manifest.push({ path: 'native/too-desktop-runtime.exe', bytes: copy(inputs.runtime, join(pkgDir, 'native/too-desktop-runtime.exe')) })
manifest.push({ path: 'resources/ffmpeg/ffmpeg.exe', bytes: copy(join(inputs.ffmpegDir, 'ffmpeg.exe'), join(pkgDir, 'resources/ffmpeg/ffmpeg.exe')) })
manifest.push({ path: 'resources/ffmpeg/ffprobe.exe', bytes: copy(join(inputs.ffmpegDir, 'ffprobe.exe'), join(pkgDir, 'resources/ffmpeg/ffprobe.exe')) })
manifest.push({ path: 'docs/theme.json', bytes: copy(join(root, 'docs/theme.json'), join(pkgDir, 'docs/theme.json')) })

// ---------------------------------------------------------------------------
// 原版组件 1：Node 助手宿主（node.exe + agent-host.js + Pi 生产依赖闭包）
// 打包态布局由 AgentService::discover 约定：<exeDir>/resources/{node,agent}
// ---------------------------------------------------------------------------
const nodeOut = join(pkgDir, 'resources/node')
manifest.push({ path: 'resources/node/node.exe', bytes: copy(join(inputs.nodeDir, 'node.exe'), join(nodeOut, 'node.exe')) })
manifest.push({ path: 'resources/node/LICENSE.txt', bytes: copy(nodeLicense, join(nodeOut, 'LICENSE.txt')) })
const nodeVerify = join(inputs.nodeDir, '.verified-sha256')
if (existsSync(nodeVerify)) manifest.push({ path: 'resources/node/.verified-sha256', bytes: copy(nodeVerify, join(nodeOut, '.verified-sha256')) })

const agentOut = join(pkgDir, 'resources/agent')
// agent-host.js 顶部 import './chunks/<hash>.js'：必须保持相对路径（不要把 chunks 改名/摊平）。
manifest.push({ path: 'resources/agent/agent-host.js', bytes: copy(inputs.agentHost, join(agentOut, 'agent-host.js')) })
manifest.push({ path: 'resources/agent/package.json', bytes: copy(join(inputs.agentStage, 'package.json'), join(agentOut, 'package.json')) })
const agentChunks = copyTree(join(root, 'out/main/chunks'), join(agentOut, 'chunks'), 'resources/agent/chunks')
// 只带 Pi 的生产依赖树（.data/build/agent 由 pnpm agent:stage 生成；不是仓库根 node_modules）。
// 排除 pnpm 元数据、.bin 垫片、source map 与类型声明，这些运行期不会被 import。
const agentModules = copyTree(join(inputs.agentStage, 'node_modules'), join(agentOut, 'node_modules'), 'resources/agent/node_modules', {
  skip: (rel, name) =>
    rel === '.modules.yaml' ||
    rel === '.package-map.json' ||
    rel === '.pnpm-workspace-state-v1.json' ||
    rel === '.pnpm' ||
    rel.startsWith('.pnpm\\') ||
    rel.startsWith('.pnpm/') ||
    rel === '.bin' ||
    rel.startsWith('.bin\\') ||
    rel.startsWith('.bin/') ||
    /\.(map|d\.ts|d\.mts|d\.cts)$/i.test(name),
})

// ---------------------------------------------------------------------------
// 原版组件 2：.NET 语音引擎（too-voice.exe + 运行文件；PDB 不随包）
// 打包态布局由 VoicePaths::exe_candidates 约定：<exeDir>/resources/voice-engine/too-voice.exe
// ---------------------------------------------------------------------------
const voiceFiles = copyTree(inputs.voiceDir, join(pkgDir, 'resources/voice-engine'), 'resources/voice-engine', {
  skip: (_rel, name) => /\.pdb$/i.test(name),
})

// 可选：随包 .NET 运行时（VoicePaths::dotnet_candidates 会设 DOTNET_ROOT）。没有就回退系统运行时。
let dotnetFiles = { bytes: 0, files: 0 }
if (dotnetDir) {
  dotnetFiles = copyTree(dotnetDir, join(pkgDir, 'resources/dotnet'), 'resources/dotnet')
}

// 许可文本必须随包分发：GPL（随包 ffmpeg）、OFL（中文字体）、BSD/MIT/ISC（Skia/egui/lucide 等）。
manifest.push({ path: 'LICENSE', bytes: copy(join(root, 'LICENSE'), join(pkgDir, 'LICENSE')) })
manifest.push({ path: 'THIRD_PARTY.md', bytes: copy(join(root, 'THIRD_PARTY.md'), join(pkgDir, 'THIRD_PARTY.md')) })
const licensesDir = join(root, 'resources/licenses')
if (!existsSync(licensesDir)) {
  console.error('缺少 resources/licenses（第三方许可文本），无法合规打包')
  process.exit(1)
}
let licenseCount = 0
for (const entry of readdirSync(licensesDir)) {
  const from = join(licensesDir, entry)
  if (!statSync(from).isFile()) continue
  copy(from, join(pkgDir, 'licenses', entry))
  licenseCount++
}
console.log(`licenses: ${licenseCount} 个许可文本 -> licenses/`)

// 使用说明：通用简洁，不含开发机路径。
writeFileSync(
  join(pkgDir, '使用说明.txt'),
  [
    'TooDesktop 便携版（新界面，Rust 引擎）',
    '',
    '启动：双击 TooDesktop.exe。首次保存设置或下载模型时会在本目录生成 data 文件夹。',
    '部署：可放在本地磁盘或网络共享盘直接运行，不需要安装本应用；但系统需已安装 Microsoft Visual C++ 2015-2022 Redistributable (x64)（干净系统通常未自带）。',
    '显卡：桌面互动与本地模型需要可用的显卡驱动。',
    '模型：在「设置 → 模型」中下载或导入，文件保存在 data/models。本包不包含任何模型权重。',
    '媒体：播放/演出使用随包附带的 ffmpeg，可播放常见视频与带透明通道的 WebM/ProRes。',
    '',
    '内置助手宿主：随包附带 Node 运行时（resources/node）与 Pi 助手宿主及其生产依赖（resources/agent），',
    '无需另装 Node 或 npm；聊天记录/会话在 data/tuling。助手需要你自己配置模型或在线服务；',
    '本版界面暂未接入在线模型密钥（发送消息时会显示上游的降级文案）。',
    '',
    '内置语音引擎：随包附带 too-voice.exe（resources/voice-engine，自带 .NET 运行时），无需另装 .NET。',
    '语音识别/唤醒词/语音合成模型需在「设置 → 模型」中下载；没有语音模型时文字聊天照常可用。',
    '语音引擎为 self-contained 发布：.NET 运行时随 resources/voice-engine 一并分发，无需系统安装。',
    '',
    '许可：本程序代码为 MIT；随包使用的第三方组件（含 ffmpeg、Node.js、Pi、.NET、字体、Skia 等）许可全文见',
    'THIRD_PARTY.md 与 licenses 文件夹（ffmpeg 为 GPL 构建，源码获取方式见 THIRD_PARTY.md 的 ffmpeg 条目；',
    'licenses/ffmpeg-GPL-3.0.txt 为 GPLv3 全文；licenses/Pi-dependency-licenses.txt 为 Pi 生产依赖清单）。',
    '',
    `版本：${version}`,
  ].join('\r\n'),
  'utf8',
)

const total = manifest.reduce((sum, entry) => sum + entry.bytes, 0)
const componentSize = (prefix) =>
  manifest.filter((entry) => entry.path === prefix || entry.path.startsWith(prefix.endsWith('/') ? prefix : `${prefix}/`)).reduce((sum, entry) => sum + entry.bytes, 0)
writeFileSync(
  join(pkgDir, 'package-manifest.json'),
  JSON.stringify(
    {
      name: pkgName,
      version,
      builtAt: new Date().toISOString(),
      components: {
        node: { path: 'resources/node', bytes: componentSize('resources/node'), version: nodeVersion || 'unknown', selfContained: true },
        agent: {
          path: 'resources/agent',
          bytes: componentSize('resources/agent'),
          package: agentPackage.name,
          piVersion: agentPackage.dependencies?.['@earendil-works/pi-coding-agent'] ?? '',
          piAiVersion: agentPackage.dependencies?.['@earendil-works/pi-ai'] ?? '',
          files: agentChunks.files + agentModules.files + 2, // + agent-host.js + package.json
          selfContained: false,
          dependencyTree: '.data/build/agent (pnpm --prod)',
        },
        voice: {
          path: 'resources/voice-engine',
          bytes: componentSize('resources/voice-engine'),
          files: voiceFiles.files,
          targetFramework: voiceTfm,
          selfContained: voiceRuntime.length === 0,
          requiresRuntime: voiceRuntime,
          dependencies: ['NAudio 2.2.1', 'SharpZipLib 1.4.2', 'sherpa-onnx 2.0.1', 'onnxruntime'],
        },
        dotnet: dotnetDir ? { path: 'resources/dotnet', bytes: componentSize('resources/dotnet'), files: dotnetFiles.files } : null,
      },
      files: manifest,
    },
    null,
    2,
  ),
  'utf8',
)

for (const entry of manifest) {
  const mb = (entry.bytes / 1048576).toFixed(2).padStart(8)
  console.log(`${mb} MB  ${entry.path}${entry.files ? `  (${entry.files} files)` : ''}`)
}
console.log(`${(total / 1048576).toFixed(1)} MB total -> ${pkgDir}`)
console.log(
  `components: node ${(componentSize('resources/node') / 1048576).toFixed(2)} MB · agent ${(componentSize('resources/agent') / 1048576).toFixed(2)} MB (${agentChunks.files + agentModules.files} files) · voice ${(componentSize('resources/voice-engine') / 1048576).toFixed(2)} MB${dotnetDir ? ` · dotnet ${(componentSize('resources/dotnet') / 1048576).toFixed(2)} MB` : ''}`,
)
if (!dotnetDir) console.log('语音引擎为 self-contained 发布：随包自带 .NET 运行时，无需系统安装（如需额外共享运行时可用 TOO_DOTNET_DIR 指定）')

let portableZip = ''
if (!noZip) {
  const zip = join(outDir, `${pkgName}.zip`)
  rmSync(zip, { force: true })
  // 必须用 Compress-Archive/.NET ZIP：Windows 自带 bsdtar 会把中文文件名写成 ANSI
  // 代码页（zip 内没有 UTF-8 标记），`使用说明.txt` 在解压端会变成乱码。
  let result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `Compress-Archive -Path '${pkgDir}' -DestinationPath '${zip}' -CompressionLevel Optimal -Force`], { stdio: 'inherit' })
  if (result.error || result.status !== 0) {
    console.warn('Compress-Archive 失败，尝试 tar.exe（注意：中文文件名可能依赖解压端代码页）')
    result = spawnSync('tar.exe', ['-a', '-c', '-f', zip, '-C', outDir, pkgName], { stdio: 'inherit' })
  }
  if (result.status !== 0) process.exit(result.status ?? 1)
  portableZip = zip
  console.log(`zip: ${zip} (${(statSync(zip).size / 1048576).toFixed(1)} MB)`)
}

// ---------------------------------------------------------------------------
// 安装器：先构建卸载器，再把便携 zip 作为 payload 内嵌进 Setup exe。
// ---------------------------------------------------------------------------
if (noInstaller) {
  console.log('跳过安装器构建（--no-installer）')
} else if (!portableZip) {
  console.log('跳过安装器构建：没有便携 zip（--no-zip）')
} else {
  buildInstaller(portableZip)
}

function buildInstaller(payloadZip) {
  const installerDir = join(root, 'apps/installer')
  const targetDir = process.env.CARGO_TARGET_DIR
    ? resolve(installerDir, process.env.CARGO_TARGET_DIR)
    : join(installerDir, 'target')
  const runCargo = (args, extraEnv = {}) => {
    console.log(`cargo ${args.join(' ')}  (cwd apps/installer)`)
    const result = spawnSync('cargo', args, {
      cwd: installerDir,
      stdio: 'inherit',
      env: { ...process.env, ...extraEnv },
    })
    if (result.error || result.status !== 0) {
      console.error(`cargo ${args.join(' ')} 失败（status=${result.status}）`)
      process.exit(result.status ?? 1)
    }
  }

  // 1) 卸载器先构建：安装器 build.rs 需要把它的 exe 嵌入安装目录。
  runCargo(['build', '--release', '--bin', 'too-desktop-uninstall'])
  const uninstaller = join(targetDir, 'release', 'too-desktop-uninstall.exe')
  if (!existsSync(uninstaller)) {
    console.error(`缺少卸载器构建产物: ${uninstaller}`)
    process.exit(1)
  }

  // 2) payload 默认就是便携 zip（内含与便携包完全相同的文件；安装器自动剥顶层目录）。
  const payloadSize = statSync(payloadZip).size
  runCargo(['build', '--release', '--bin', 'too-desktop-installer'], {
    TOO_INSTALLER_PAYLOAD: payloadZip,
    TOO_INSTALLER_UNINSTALLER_EXE: uninstaller,
  })
  const built = join(targetDir, 'release', 'too-desktop-installer.exe')
  if (!existsSync(built)) {
    console.error(`缺少安装器构建产物: ${built}`)
    process.exit(1)
  }
  const setupName = `TooDesktop-Setup-${version}-x64.exe`
  const setup = join(outDir, setupName)
  rmSync(setup, { force: true })
  copyFileSync(built, setup)
  const setupSize = statSync(setup).size
  if (setupSize < payloadSize) {
    console.error(`安装器体积异常: Setup ${setupSize} < payload ${payloadSize}`)
    process.exit(1)
  }
  for (const marker of [`TOODESKTOP-INSTALLER-V${version}`, `TOODESKTOP-SETUP-PAYLOAD-V${version}`]) {
    if (!fileContains(setup, marker)) {
      console.error(`安装器缺少嵌入标记: ${marker}`)
      process.exit(1)
    }
  }
  console.log(`setup: ${setup} (${(setupSize / 1048576).toFixed(1)} MB; payload ${(payloadSize / 1048576).toFixed(1)} MB, uninstaller ${(statSync(uninstaller).size / 1048576).toFixed(1)} MB)`)
}

// 分块搜索 exe 内的 ASCII 标记（不把 ~300 MB Setup 整个读进内存）。
function fileContains(file, needle) {
  const target = Buffer.from(needle, 'ascii')
  const chunkSize = 4 * 1024 * 1024
  const fd = openSync(file, 'r')
  try {
    const buffer = Buffer.alloc(chunkSize + target.length - 1)
    let carry = 0
    for (;;) {
      const read = readSync(fd, buffer, carry, chunkSize, null)
      if (read <= 0) return false
      const view = buffer.subarray(0, carry + read)
      if (view.includes(target)) return true
      carry = Math.min(target.length - 1, view.length)
      view.copy(buffer, 0, view.length - carry)
    }
  } finally {
    closeSync(fd)
  }
}



