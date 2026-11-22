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
  exit $taskCode
} finally { Pop-Location }
