$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskShell = New-Object -ComObject WScript.Shell
$taskShortcut = $taskShell.CreateShortcut((Join-Path $taskRoot 'TooDesktop.lnk'))
$taskShortcut.TargetPath = Join-Path $taskRoot 'node_modules\electron\dist\electron.exe'
$taskShortcut.Arguments = '"' + $taskRoot + '"'
$taskShortcut.WorkingDirectory = $taskRoot
$taskShortcut.IconLocation = (Join-Path $taskRoot 'resources\branding\TooDesktop.ico') + ',0'
$taskShortcut.Description = 'TooDesktop - 本地桌面与演出编辑器'
$taskShortcut.Save()
Write-Output 'Created TooDesktop.lnk in the project directory.'
