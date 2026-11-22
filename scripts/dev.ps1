param([string]$Task = 'dev', [Parameter(ValueFromRemainingArguments=$true)][string[]]$ExtraArgs)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskBundle = Join-Path $env:USERPROFILE '.cache\codex-runtimes\codex-primary-runtime\dependencies'
$taskBins = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { @((Join-Path $taskRoot '.runtime\node-arm64'), (Join-Path $taskRoot '.tools\node'), (Join-Path $taskRoot '.tools\cargo\bin')) } else { @((Join-Path $taskBundle 'node\bin'), (Join-Path $taskBundle 'bin\fallback'),(Join-Path $taskBundle 'native\git\cmd'), (Join-Path $taskRoot '.tools\node'), (Join-Path $taskRoot '.tools\cargo\bin')) }
$env:PATH = ($taskBins -join ';') + ';' + $env:PATH
$env:NO_PROXY = 'localhost,127.0.0.1,::1'
$env:OPENCLAW_HOME = Join-Path $taskRoot '.runtime\openclaw-home'
$env:OPENCLAW_STATE_DIR = Join-Path $taskRoot '.runtime\openclaw-state'
$taskProxy = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
if ($taskProxy.ProxyEnable -eq 1 -and $taskProxy.ProxyServer -match '^([^=;]+:\d+)$') {
  $env:HTTPS_PROXY = 'http://' + $Matches[1]
  $env:HTTP_PROXY = $env:HTTPS_PROXY
  $env:NODE_USE_ENV_PROXY = '1'
  $env:ELECTRON_GET_USE_PROXY = '1'
  $env:GLOBAL_AGENT_HTTP_PROXY = $env:HTTPS_PROXY
}
$taskPnpm = Get-Command pnpm.cmd -ErrorAction SilentlyContinue
if ($taskPnpm) { $taskPnpmPath = $taskPnpm.Source } else { $taskPnpmPath = Join-Path $taskBundle 'bin\fallback\pnpm.cmd' }
$taskLocalPnpm = Join-Path $taskRoot '.tools\pnpm\bin\pnpm.cjs'
if (-not (Test-Path -LiteralPath $taskPnpmPath) -and -not (Test-Path -LiteralPath $taskLocalPnpm)) { throw 'Missing pnpm. Install Node 24 and pnpm, then retry.' }
Push-Location $taskRoot
try {
  $taskArguments = if ($Task -eq 'install') { @('install') + $ExtraArgs } else { @('run', $Task) + $ExtraArgs }
  if (Test-Path -LiteralPath $taskLocalPnpm) { $env:pnpm_config_manage_package_manager_versions='false'; & node $taskLocalPnpm @taskArguments } else { & $taskPnpmPath @taskArguments }
  exit $LASTEXITCODE
} finally { Pop-Location }
