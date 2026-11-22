$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRuntime=Join-Path $taskRoot '.tools\arm64-runtime'
$taskArchive=Join-Path $taskRoot '.tools\setup\rustc-1.98.0-aarch64-pc-windows-gnullvm.tar.xz'
$taskHash='accb94c0d53c3759162dad8f10c036069f06861cf8fe5a71f52290a216fd5698'
$taskDll=Join-Path $taskRuntime 'libunwind.dll'
$taskDllHash='e43dae67731d39d31e7bf4e6eb01444f40b8b33777d4b7df82b82ed6929a7f11'
function Get-TaskHash([string]$Path) {
 $stream=[IO.File]::OpenRead($Path);$sha=[Security.Cryptography.SHA256]::Create()
 try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant() } finally { $sha.Dispose();$stream.Dispose() }
}
New-Item -ItemType Directory -Path $taskRuntime,(Split-Path -Parent $taskArchive) -Force|Out-Null
if(-not (Test-Path -LiteralPath $taskArchive) -or (Get-TaskHash $taskArchive) -ne $taskHash){
 [Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
 $taskDownload=[Net.WebClient]::new()
 try { $taskDownload.DownloadFile('https://static.rust-lang.org/dist/rustc-1.98.0-aarch64-pc-windows-gnullvm.tar.xz',($taskArchive+'.partial')) } finally { $taskDownload.Dispose() }
 if((Get-TaskHash ($taskArchive+'.partial')) -ne $taskHash){throw 'ARM Rust archive checksum mismatch'}
 Move-Item -LiteralPath ($taskArchive+'.partial') -Destination $taskArchive -Force
}
$taskPrefix='rustc-1.98.0-aarch64-pc-windows-gnullvm'
$taskSevenZip=(& node (Join-Path $PSScriptRoot 'builder-7zip.mjs')|Select-Object -Last 1).Trim()
if(-not (Test-Path -LiteralPath $taskSevenZip)){throw 'Builder 7zip is unavailable'}
& $taskSevenZip e -y "-o$taskRuntime" $taskArchive | Out-Null
if($LASTEXITCODE -ne 0){throw 'Cannot unpack ARM Rust archive'}
& $taskSevenZip x -y "-o$taskRuntime" (Join-Path $taskRuntime ($taskPrefix+'.tar')) "$taskPrefix/rustc/lib/rustlib/aarch64-pc-windows-gnullvm/bin/libunwind.dll" "$taskPrefix/COPYRIGHT" "$taskPrefix/LICENSE-APACHE" "$taskPrefix/LICENSE-MIT" | Out-Null
if($LASTEXITCODE -ne 0){throw 'Cannot extract ARM Rust runtime'}
Copy-Item -LiteralPath (Join-Path $taskRuntime "$taskPrefix/rustc/lib/rustlib/aarch64-pc-windows-gnullvm/bin/libunwind.dll") -Destination $taskDll -Force
if((Get-TaskHash $taskDll) -ne $taskDllHash){throw 'ARM unwind checksum mismatch'}
Copy-Item -LiteralPath (Join-Path $taskRuntime "$taskPrefix/COPYRIGHT") -Destination (Join-Path $taskRoot 'resources/licenses/Rust-Compiler-Runtime-COPYRIGHT.txt') -Force
Copy-Item -LiteralPath (Join-Path $taskRuntime "$taskPrefix/LICENSE-APACHE") -Destination (Join-Path $taskRoot 'resources/licenses/Rust-Compiler-Runtime-Apache-2.0.txt') -Force
Copy-Item -LiteralPath (Join-Path $taskRuntime "$taskPrefix/LICENSE-MIT") -Destination (Join-Path $taskRoot 'resources/licenses/Rust-Compiler-Runtime-MIT.txt') -Force
Write-Output 'Verified ARM64 libunwind from pinned Rust 1.98.0 archive'
