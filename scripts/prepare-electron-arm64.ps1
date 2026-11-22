$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskArchive=Join-Path $taskRoot '.tools\setup\electron-v44.1.1-win32-arm64.zip'
$taskExpected='07ca88c8b4e487e15efb8719dccab86e225948d2b1f2fe1967910dcfac89ee16'
function Get-ElectronHash([string]$Path) {
 $stream=[IO.File]::OpenRead($Path);$sha=[Security.Cryptography.SHA256]::Create()
 try{return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant()}finally{$sha.Dispose();$stream.Dispose()}
}
New-Item -ItemType Directory -Path (Split-Path -Parent $taskArchive) -Force|Out-Null
if(-not (Test-Path -LiteralPath $taskArchive) -or (Get-ElectronHash $taskArchive) -ne $taskExpected){
 [Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
 $taskClient=[Net.WebClient]::new()
 try{$taskClient.DownloadFile('https://registry.npmmirror.com/-/binary/electron/44.1.1/electron-v44.1.1-win32-arm64.zip',($taskArchive+'.partial'))}finally{$taskClient.Dispose()}
 if((Get-ElectronHash ($taskArchive+'.partial')) -ne $taskExpected){throw 'Electron ARM64 checksum mismatch'}
 Move-Item -LiteralPath ($taskArchive+'.partial') -Destination $taskArchive -Force
}
Write-Output 'Verified pinned Electron 44.1.1 ARM64 distribution'
