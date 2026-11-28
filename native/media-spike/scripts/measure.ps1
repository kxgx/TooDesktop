# External sampling harness: launches media-spike, samples WorkingSet/CPU with
# PowerShell Get-Process (the report's authoritative numbers), sums ffmpeg
# children, and stores per-run JSON next to the stats file.
param(
  [Parameter(Mandatory = $true)][string]$Name,
  [Parameter(Mandatory = $true)][string]$AppArgs,
  [int]$WarmupSec = 3,
  [int]$SampleSec = 8,
  [int]$Reps = 3,
  [string]$OutDir = 'evidence\samples',
  [string]$Exe = 'target\release\media-spike.exe'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$Exe = (Resolve-Path $Exe).Path
$cores = [Environment]::ProcessorCount
$results = @()

for ($rep = 1; $rep -le $Reps; $rep++) {
  $work = Join-Path $OutDir "$Name-rep$rep"
  New-Item -ItemType Directory -Force -Path $work | Out-Null
  $statsPath = Join-Path $work 'stats.json'
  $stdoutPath = Join-Path $work 'stdout.txt'
  $stderrPath = Join-Path $work 'stderr.txt'
  $argsWithStats = "$AppArgs --stats `"$statsPath`""
  if ($AppArgs -notmatch '--auto-exit-secs' -and $AppArgs -notmatch '--hold-secs') {
    $argsWithStats += " --auto-exit-secs $($WarmupSec + $SampleSec + 3)"
  }
  $startedAt = [DateTime]::UtcNow
  $process = Start-Process -FilePath $Exe -ArgumentList $argsWithStats -PassThru -WindowStyle Normal `
    -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
  Start-Sleep -Seconds $WarmupSec
  $samples = @()
  $sampleStart = [DateTime]::UtcNow
  $lastCpu = 0.0
  for ($i = 0; $i -lt ($SampleSec * 4); $i++) {
    if ($process.HasExited) { break }
    $process.Refresh()
    $appMb = $process.WorkingSet64 / 1MB
    $appPrivate = $process.PrivateMemorySize64 / 1MB
    $cpu = $process.TotalProcessorTime.TotalSeconds
    $childIds = @()
    $childMb = 0.0
    $childCpu = 0.0
    $otherChildMb = 0.0
    $childNames = @()
    # The ffmpeg backend uses one short-lived ffmpeg child. Querying WMI for
    # the full process tree every 250 ms is several orders of magnitude more
    # expensive; enumerate the known media children instead.
    $mediaChildren = @(Get-Process -Name ffmpeg,ffprobe -ErrorAction SilentlyContinue)
    foreach ($child in $mediaChildren) {
      if ($child.Id -ne $process.Id) {
        $childNames += $child.ProcessName
        $childMb += $child.WorkingSet64 / 1MB
        $childCpu += $child.TotalProcessorTime.TotalSeconds
      }
    }
    $samples += [pscustomobject]@{
      t_ms = [math]::Round(([DateTime]::UtcNow - $sampleStart).TotalMilliseconds, 1)
      app_ws_mb = [math]::Round($appMb, 1)
      child_ws_mb = [math]::Round($childMb, 1)
      other_child_ws_mb = [math]::Round($otherChildMb, 1)
      total_ws_mb = [math]::Round($appMb + $childMb, 1)
      app_private_mb = [math]::Round($appPrivate, 1)
      app_cpu_s = [math]::Round($cpu, 3)
      child_cpu_s = [math]::Round($childCpu, 3)
      children = $childNames.Count
      child_names = ($childNames -join ',')
    }
    Start-Sleep -Milliseconds 250
  }
  $sampleEnd = [DateTime]::UtcNow
  $wall = ($sampleEnd - $sampleStart).TotalSeconds
  if ($samples.Count -ge 2) {
    $appCpuUsed = $samples[-1].app_cpu_s - $samples[0].app_cpu_s
    $childCpuUsed = $samples[-1].child_cpu_s - $samples[0].child_cpu_s
  } else {
    $appCpuUsed = 0.0; $childCpuUsed = 0.0
  }
  $appCpuPct = if ($wall -gt 0) { $appCpuUsed / $wall * 100.0 } else { 0 }
  $totalCpuPct = if ($wall -gt 0) { [math]::Max(0.0, $appCpuUsed + $childCpuUsed) / $wall * 100.0 } else { 0 }
  $ws = @($samples | ForEach-Object { $_.app_ws_mb })
  $totalWs = @($samples | ForEach-Object { $_.total_ws_mb })
  $stat = {
    param($values)
    if ($values.Count -eq 0) { return [pscustomobject]@{ min = 0; mean = 0; p95 = 0; max = 0 } }
    $sorted = $values | Sort-Object
    $p95Index = [math]::Min($sorted.Count - 1, [math]::Ceiling($sorted.Count * 0.95) - 1)
    [pscustomobject]@{
      min = [math]::Round(($sorted | Measure-Object -Minimum).Minimum, 1)
      mean = [math]::Round(($sorted | Measure-Object -Average).Average, 1)
      p95 = [math]::Round($sorted[$p95Index], 1)
      max = [math]::Round(($sorted | Measure-Object -Maximum).Maximum, 1)
    }
  }
  $appStat = & $stat $ws
  $totalStat = & $stat $totalWs
  $launchWait = ([DateTime]::UtcNow - $startedAt).TotalSeconds
  if (-not $process.HasExited) {
    try { $process.WaitForExit(30000) | Out-Null } catch {}
  }
  $statsJson = $null
  if (Test-Path $statsPath) { $statsJson = Get-Content $statsPath -Raw | ConvertFrom-Json }
  $result = [pscustomobject]@{
    name = $Name
    rep = $rep
    args = $AppArgs
    exe_bytes = (Get-Item $Exe).Length
    cores = $cores
    wall_s = [math]::Round($wall, 2)
    sample_count = $samples.Count
    app_ws_mb = $appStat
    total_ws_mb = $totalStat
    app_cpu_pct_one_core = [math]::Round($appCpuPct, 2)
    total_cpu_pct_one_core = [math]::Round($totalCpuPct, 2)
    app_cpu_pct_all_cores = [math]::Round($appCpuPct / $cores, 2)
    total_cpu_pct_all_cores = [math]::Round($totalCpuPct / $cores, 2)
    child_processes_max = ($samples | Measure-Object -Property children -Maximum).Maximum
    process_elapsed_s = [math]::Round($launchWait, 2)
    app_stats = $statsJson
    samples = $samples
  }
  $result | ConvertTo-Json -Depth 8 | Set-Content -Path (Join-Path $work 'measure.json') -Encoding UTF8
  $samples | Export-Csv -Path (Join-Path $work 'samples.csv') -NoTypeInformation -Encoding UTF8
  $results += $result
  if (-not $process.HasExited) { $process.Kill() }
}
$summary = [pscustomobject]@{
  name = $Name
  reps = $results.Count
  app_ws_min_mean_max = ($results | ForEach-Object { $_.app_ws_mb.mean })
  total_ws_min_mean_max = ($results | ForEach-Object { $_.total_ws_mb.mean })
  app_cpu_one_core = ($results | ForEach-Object { $_.app_cpu_pct_one_core })
  total_cpu_one_core = ($results | ForEach-Object { $_.total_cpu_pct_one_core })
  startup_ms = ($results | ForEach-Object { $_.app_stats.startup_ms })
  present_fps = ($results | ForEach-Object { $_.app_stats.present_fps })
  decode_fps = ($results | ForEach-Object { $_.app_stats.decode_fps })
  switch_gap_ms = ($results | ForEach-Object { $_.app_stats.switch_gap_ms })
  runs = $results
}
$summary | ConvertTo-Json -Depth 10 | Set-Content -Path (Join-Path $OutDir "$Name-summary.json") -Encoding UTF8
$summary | Select-Object name, reps, app_ws_min_mean_max, total_ws_min_mean_max, app_cpu_one_core, total_cpu_one_core, startup_ms, present_fps, decode_fps | Format-List
