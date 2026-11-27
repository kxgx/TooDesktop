$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = Join-Path $taskRoot '.tools\rustup'
$env:CARGO_HOME = Join-Path $taskRoot '.tools\cargo'
$env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH
$taskProxy = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
if ($taskProxy.ProxyEnable -eq 1 -and $taskProxy.ProxyServer -match '^([^=;]+:\d+)$') {
  $env:HTTPS_PROXY = 'http://' + $Matches[1]
}
$taskRustup = Join-Path $env:CARGO_HOME 'bin\rustup.exe'
if (Test-Path -LiteralPath $taskRustup) {
  & $taskRustup toolchain install 1.98.0-x86_64-pc-windows-gnullvm --profile minimal --component rust-mingw --component rustfmt
  & $taskRustup default 1.98.0-x86_64-pc-windows-gnullvm
} else {
  & (Join-Path $taskRoot '.tools\setup\rustup-init.exe') -y --no-modify-path --default-host x86_64-pc-windows-gnullvm --default-toolchain 1.98.0 --profile minimal --component rust-mingw --component rustfmt
}
# 安装命令的退出码可能被 rustup 自检等无关因素污染；以「工具链真实可用」为准。
& (Join-Path $env:CARGO_HOME 'bin\rustc.exe') --version
if ($LASTEXITCODE -ne 0) { throw 'Rust toolchain installation failed' }
& (Join-Path $env:CARGO_HOME 'bin\cargo.exe') --version
if ($LASTEXITCODE -ne 0) { throw 'Rust toolchain installation failed' }
