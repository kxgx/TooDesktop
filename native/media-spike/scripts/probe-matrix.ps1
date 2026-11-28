param(
  [string]$OutDir = 'evidence\probes'
)
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$exe = (Resolve-Path 'target\release\media-spike.exe').Path
$ff = (Get-ChildItem '.tools\ffmpeg-shared' -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName
$ffprobe = Join-Path (Split-Path $ff) 'ffprobe.exe'
$cases = @(
  @{ name = 'synthetic-1080p'; path = 'fixtures/clip-1080p30.mp4' },
  @{ name = 'synthetic-4k'; path = 'fixtures/clip-4k30.mp4' },
  @{ name = 'alpha-vp9-720p'; path = 'fixtures/alpha-vp9-720p.webm' },
  @{ name = 'prores-alpha'; path = 'fixtures/alpha-prores4444-640x360.mov' },
  @{ name = 'real-1440p'; path = 'fixtures/real-1440p.mp4' }
)
$all = @()
foreach ($case in $cases) {
  foreach ($backend in 'mf', 'ffprobe', 'ffmpeg') {
    $reports = @()
    for ($rep = 1; $rep -le 3; $rep++) {
      $thumb = Join-Path $OutDir ("thumb-$($case.name)-$backend.png")
      $reportPath = Join-Path $OutDir ("probe-$($case.name)-$backend-rep$rep.json")
      $args = @('--probe', $case.path, '--probe-backend', $backend, '--report', $reportPath)
      if ($backend -ne 'ffprobe') { $args += @('--thumb', $thumb) }
      if ($backend -eq 'ffmpeg') { $args += @('--ffmpeg', $ff) }
      $sw = [Diagnostics.Stopwatch]::StartNew()
      & $exe @args *> $null
      $wall = $sw.Elapsed.TotalMilliseconds
      if (Test-Path $reportPath) {
        $j = Get-Content $reportPath -Raw | ConvertFrom-Json
        $j | Add-Member -NotePropertyName wall_ms -NotePropertyValue ([math]::Round($wall, 1)) -Force
        $reports += $j
      } else {
        $reports += [pscustomobject]@{ backend = $backend; error = 'no report'; wall_ms = [math]::Round($wall, 1) }
      }
    }
    $ok = @($reports | Where-Object { $_.width })
    $summary = [pscustomobject]@{
      case = $case.name
      path = $case.path
      backend = $backend
      reps = $reports.Count
      width = ($ok | Select-Object -First 1).width
      height = ($ok | Select-Object -First 1).height
      duration_ms = ($ok | Select-Object -First 1).duration_ms
      has_alpha = ($ok | Select-Object -First 1).has_alpha
      open_ms = @($ok | ForEach-Object { $_.open_ms })
      first_frame_ms = @($ok | ForEach-Object { $_.first_frame_ms })
      thumbnail_ms = @($ok | ForEach-Object { $_.thumbnail_ms })
      total_ms = @($ok | ForEach-Object { $_.total_ms })
      wall_ms = @($reports | ForEach-Object { $_.wall_ms })
      thumbnail_bytes = @($ok | ForEach-Object { $_.thumbnail_bytes })
      errors = @($reports | Where-Object { $_.error } | ForEach-Object { $_.error })
    }
    $all += $summary
    $summary | ConvertTo-Json -Depth 6
  }
}
$all | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $OutDir 'probe-summary.json') -Encoding UTF8
