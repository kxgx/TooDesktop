param([ValidateSet('ollama','lively','dotnet','dotnet-desktop','rustup')][string]$Name = 'ollama')
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskManifest = Get-Content -Encoding UTF8 -LiteralPath (Join-Path $taskRoot 'config/runtimes.json') -Raw | ConvertFrom-Json
$taskAsset = $taskManifest.$Name
$taskDownloadDir = Join-Path $taskRoot '.cache/downloads'
$taskDestination = Join-Path $taskRoot $taskAsset.destination
[void](New-Item -ItemType Directory -Force -Path $taskDownloadDir)
$taskArchive = Join-Path $taskDownloadDir $taskAsset.archive
$taskAlgorithm = if ($taskAsset.sha512) { 'SHA512' } else { 'SHA256' }
$taskExpected = if ($taskAsset.sha512) { $taskAsset.sha512 } else { $taskAsset.sha256 }
$taskComplete = Join-Path $taskDestination ('.' + $Name + '-verified-' + $taskAlgorithm.ToLowerInvariant())
$taskPayloadExists = ($taskAsset.kind -ne 'file') -or (Test-Path -LiteralPath (Join-Path $taskDestination $taskAsset.archive))
if ($taskPayloadExists -and (Test-Path -LiteralPath $taskComplete) -and (Get-Content -LiteralPath $taskComplete -Raw).Trim() -eq $taskExpected) {
  Write-Output "$Name $($taskAsset.version) already verified."
  exit 0
}
$taskCurlArgs = @('--fail', '--location', '--silent', '--show-error', '--connect-timeout', '30', '--speed-limit', '1024', '--speed-time', '120', '--retry', '5', '--retry-delay', '3', '--continue-at', '-', '--output', $taskArchive)
$taskProxy = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
if ($taskProxy.ProxyEnable -eq 1 -and $taskProxy.ProxyServer -match '^([^=;]+:\d+)$') {
  $taskCurlArgs += @('--proxy', ('http://' + $Matches[1]))
}
Write-Output "Downloading $Name $($taskAsset.version), $($taskAsset.bytes) bytes. Resume is enabled."
& curl.exe @taskCurlArgs $taskAsset.url
if ($LASTEXITCODE -ne 0) { throw "Download failed with exit code $LASTEXITCODE. Partial download is retained." }
$taskActual = (Get-FileHash -LiteralPath $taskArchive -Algorithm $taskAlgorithm).Hash.ToLowerInvariant()
if ($taskActual -ne $taskExpected) { throw "$taskAlgorithm verification failed. Archive has not been executed or extracted." }
Write-Output 'Checksum verified. Preparing official runtime.'
[void](New-Item -ItemType Directory -Force -Path $taskDestination)
if ($taskAsset.kind -eq 'file') {
  Copy-Item -LiteralPath $taskArchive -Destination (Join-Path $taskDestination $taskAsset.archive)
} else {
  Expand-Archive -LiteralPath $taskArchive -DestinationPath $taskDestination -Force
}
[System.IO.File]::WriteAllText($taskComplete, $taskActual)
Write-Output "Ready: $taskDestination"
