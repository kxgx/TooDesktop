param([ValidateSet('build','test')][string]$Task = 'build', [ValidateSet('x64','arm64')][string]$Architecture = 'x64')
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = Join-Path $taskRoot '.tools\rustup'
$env:CARGO_HOME = Join-Path $taskRoot '.tools\cargo'
$env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
$taskNativeSysroot = (& rustc --print sysroot).Trim()
$env:PATH = "$taskNativeSysroot\bin;$env:PATH"
$taskTriple = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-gnullvm' } else { 'x86_64-pc-windows-gnullvm' }
if ($Architecture -eq 'arm64' -and $Task -eq 'test' -and $env:PROCESSOR_ARCHITECTURE -ne 'ARM64') { throw 'ARM64 native tests must run on the target device' }
if ($Architecture -eq 'arm64' -and $Task -eq 'build') {
  & (Join-Path $PSScriptRoot 'prepare-native-arm64.ps1')
  & rustup target add $taskTriple
  if ($LASTEXITCODE -ne 0) { throw 'Cannot prepare Rust ARM target' }
  & rustup component add rust-mingw --target $taskTriple
  if ($LASTEXITCODE -ne 0) { throw 'Cannot prepare Rust ARM libraries' }
}
$taskProxy = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
if ($taskProxy.ProxyEnable -eq 1 -and $taskProxy.ProxyServer -match '^([^=;]+:\d+)$') { $env:HTTPS_PROXY = 'http://' + $Matches[1] }
Push-Location (Join-Path $taskRoot 'native\desktop-runtime')
try {
  & cargo $Task --release --locked --target $taskTriple
  $taskCode = $LASTEXITCODE
  if ($taskCode -eq 0 -and $Task -eq 'build') {
    $taskSysroot = (& rustc --print sysroot).Trim()
    $taskUnwind = if ($Architecture -eq 'arm64') { Join-Path $taskRoot '.tools\arm64-runtime\libunwind.dll' } else { Join-Path $taskSysroot 'bin\libunwind.dll' }
    if (-not (Test-Path -LiteralPath $taskUnwind)) { throw 'Missing matching native unwind runtime; see docs/contracts/windows-arm64-v1.md' }
    Copy-Item -LiteralPath $taskUnwind -Destination "target\$taskTriple\release\libunwind.dll" -Force
  }
} finally { Pop-Location }
if ($taskCode -ne 0) { exit $taskCode }
# too-core（底层核心：下载/校验/解压/模型导入/硬件检测）。走 MSVC 工具链 + 静态 CRT：
# 产出零运行时 DLL 的单文件 exe，不依赖 gnullvm/mingw-clang，也不需要 libunwind.dll（VS Build Tools 即可）。
# 注意必须连 host 工具链一起切到 MSVC（rustup run），否则 host 构建脚本仍用 gnullvm 的 clang 链接器而失败。
# 构建产物复制到打包规范路径 target\release\too-core.exe（electron-builder 映射为 resources\too-core\too-core.exe）。
Push-Location (Join-Path $taskRoot 'native\too-core')
$savedRustflags = $env:RUSTFLAGS
# 太-core 必须完全脱离 gnullvm：把 gnullvm 的裸工具目录从 PATH 摘除（否则 cargo 会捡到 gnullvm 的 rustc，
# host 构建脚本仍按 gnullvm 链接而失败），只保留 rustup 垫片；构建结束恢复。
$savedPath = $env:PATH
$env:PATH = ($env:PATH -split ';' | Where-Object { $_ -and $_.TrimEnd('\') -ne $taskNativeSysroot.TrimEnd('\') + '\bin' -and $_.TrimEnd('\') -ne (Join-Path $taskNativeSysroot 'bin').TrimEnd('\') }) -join ';'
try {
  $taskCoreHost = 'stable-x86_64-pc-windows-msvc'
  $taskCoreTriple = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
  # 安装命令的退出码可能被 rustup 自检等无关因素污染；以「工具链真实可用」为准。
  & rustup toolchain install $taskCoreHost --profile minimal
  & rustup run $taskCoreHost rustc --version | Out-Null
  if ($LASTEXITCODE -ne 0) { throw 'Cannot install MSVC Rust toolchain for too-core' }
  if ($Architecture -eq 'arm64') {
    & rustup target add $taskCoreTriple --toolchain $taskCoreHost
    & rustup run $taskCoreHost rustc --print target-list | Select-String -SimpleMatch $taskCoreTriple | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Cannot install MSVC Rust target for too-core' }
  }
  $env:RUSTFLAGS = (@('-C target-feature=+crt-static', $savedRustflags) | Where-Object { $_ }) -join ' '
  & rustup run $taskCoreHost cargo $Task --release --locked --target $taskCoreTriple
  $taskCode = $LASTEXITCODE
  if ($taskCode -eq 0 -and $Task -eq 'build') {
    New-Item -ItemType Directory -Force -Path 'target\release' | Out-Null
    Copy-Item -LiteralPath "target\$taskCoreTriple\release\too-core.exe" -Destination 'target\release\too-core.exe' -Force
  }
} finally {
  $env:RUSTFLAGS = $savedRustflags
  $env:PATH = $savedPath
  Pop-Location
}
exit $taskCode
