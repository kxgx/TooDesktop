$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskElectron = Join-Path $taskRoot 'node_modules\electron\dist\electron.exe'
if (-not (Test-Path -LiteralPath (Join-Path $taskRoot 'out\main\index.js'))) { throw '应用尚未构建，请先完成构建再启动' }
Start-Process -FilePath $taskElectron -ArgumentList ('"' + $taskRoot + '"') -WorkingDirectory $taskRoot -WindowStyle Normal
