// 组装新栈（egui/Skia）便携包：TooDesktop-Portable-<version>-x64.zip
//
// 用法（在仓库根）:
//   node scripts/package-egui.mjs [--out dist-egui] [--no-zip]
//
// 可用环境变量覆盖输入（CI 与本地通用）:
//   EGUI_APP_EXE     默认 apps/desktop-egui/target/release/too-desktop-egui.exe
//   TOO_CORE_EXE     默认 native/too-core/target/release/too-core.exe
//   TOO_RUNTIME_EXE  默认 native/desktop-runtime/target/x86_64-pc-windows-msvc/release/too-desktop-runtime.exe
//   TOO_FFMPEG_DIR   可指定 ffmpeg 所在目录（需要 ffmpeg.exe 与 ffprobe.exe）
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { spawnSync } from 'node:child_process'

const root = resolve(import.meta.dirname, '..')
const argOut = process.argv.indexOf('--out')
const outDir = resolve(root, argOut > 0 ? process.argv[argOut + 1] : 'dist-egui')
const noZip = process.argv.includes('--no-zip')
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

const inputs = {
  app: process.env.EGUI_APP_EXE || join(root, 'apps/desktop-egui/target/release/too-desktop-egui.exe'),
  core: process.env.TOO_CORE_EXE || join(root, 'native/too-core/target/release/too-core.exe'),
  runtime: process.env.TOO_RUNTIME_EXE || join(root, 'native/desktop-runtime/target/x86_64-pc-windows-msvc/release/too-desktop-runtime.exe'),
  ffmpegDir,
}

const missing = []
for (const [key, value] of Object.entries(inputs)) {
  if (key === 'ffmpegDir') {
    for (const name of ['ffmpeg.exe', 'ffprobe.exe']) if (!existsSync(join(value, name))) missing.push(join(value, name))
  } else if (!existsSync(value)) missing.push(value)
}
if (missing.length) {
  console.error('缺少打包输入:\n  ' + missing.join('\n  '))
  process.exit(1)
}

rmSync(pkgDir, { recursive: true, force: true })
mkdirSync(join(pkgDir, 'resources/too-core'), { recursive: true })
mkdirSync(join(pkgDir, 'resources/ffmpeg'), { recursive: true })
mkdirSync(join(pkgDir, 'native'), { recursive: true })
mkdirSync(join(pkgDir, 'docs'), { recursive: true })

const copy = (from, to) => {
  mkdirSync(dirname(to), { recursive: true })
  copyFileSync(from, to)
  return statSync(to).size
}

const manifest = []
manifest.push(['TooDesktop.exe', copy(inputs.app, join(pkgDir, 'TooDesktop.exe'))])
manifest.push(['resources/too-core/too-core.exe', copy(inputs.core, join(pkgDir, 'resources/too-core/too-core.exe'))])
manifest.push(['native/too-desktop-runtime.exe', copy(inputs.runtime, join(pkgDir, 'native/too-desktop-runtime.exe'))])
manifest.push(['resources/ffmpeg/ffmpeg.exe', copy(join(inputs.ffmpegDir, 'ffmpeg.exe'), join(pkgDir, 'resources/ffmpeg/ffmpeg.exe'))])
manifest.push(['resources/ffmpeg/ffprobe.exe', copy(join(inputs.ffmpegDir, 'ffprobe.exe'), join(pkgDir, 'resources/ffmpeg/ffprobe.exe'))])
manifest.push(['docs/theme.json', copy(join(root, 'docs/theme.json'), join(pkgDir, 'docs/theme.json'))])

// 许可文本必须随包分发：GPL（随包 ffmpeg）、OFL（中文字体）、BSD/MIT/ISC（Skia/egui/lucide 等）。
manifest.push(['LICENSE', copy(join(root, 'LICENSE'), join(pkgDir, 'LICENSE'))])
manifest.push([
  'THIRD_PARTY.md',
  copy(join(root, 'THIRD_PARTY.md'), join(pkgDir, 'THIRD_PARTY.md')),
])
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
    '模型：在「设置 → 模型」中下载或导入，文件保存在 data/app/models。',
    '媒体：播放/演出使用随包附带的 ffmpeg，可播放常见视频与带透明通道的 WebM/ProRes。',
    '',
    '许可：本程序代码为 MIT；随包使用的第三方组件（含 ffmpeg、字体、Skia 等）许可全文见',
    'THIRD_PARTY.md 与 licenses 文件夹（ffmpeg 为 GPL 构建，源码获取方式见 THIRD_PARTY.md 的 ffmpeg 条目；licenses/ffmpeg-GPL-3.0.txt 为 GPLv3 全文）。',
    '',
    `版本：${version}`,
  ].join('\r\n'),
  'utf8',
)

writeFileSync(
  join(pkgDir, 'package-manifest.json'),
  JSON.stringify({ name: pkgName, version, builtAt: new Date().toISOString(), files: manifest.map(([path, bytes]) => ({ path, bytes })) }, null, 2),
  'utf8',
)

const total = manifest.reduce((sum, [, bytes]) => sum + bytes, 0)
for (const [path, bytes] of manifest) console.log(`${(bytes / 1048576).toFixed(2).padStart(8)} MB  ${path}`)
console.log(`${(total / 1048576).toFixed(1)} MB total -> ${pkgDir}`)

if (!noZip) {
  const zip = join(outDir, `${pkgName}.zip`)
  rmSync(zip, { force: true })
  const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `Compress-Archive -Path '${pkgDir}' -DestinationPath '${zip}' -CompressionLevel Optimal -Force`], { stdio: 'inherit' })
  if (result.status !== 0) process.exit(result.status ?? 1)
  console.log(`zip: ${zip} (${(statSync(zip).size / 1048576).toFixed(1)} MB)`)
}






