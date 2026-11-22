$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskElectron = Join-Path $taskRoot 'node_modules\electron\dist\electron.exe'
if (-not (Test-Path -LiteralPath (Join-Path $taskRoot 'out\main\index.js'))) { throw 'Run scripts\dev.cmd build before launching.' }
Start-Process -FilePath $taskElectron -ArgumentList ('"' + $taskRoot + '"') -WorkingDirectory $taskRoot -WindowStyle Normal
