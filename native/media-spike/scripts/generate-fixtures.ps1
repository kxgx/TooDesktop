# Regenerate the media fixtures used by the spike.
# Requires ffmpeg/ffprobe on PATH (ffmpeg 9.0 from scoop in the measured run).
param(
  [string]$Out = (Join-Path $PSScriptRoot '..\fixtures')
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
Write-Host "fixtures -> $Out"

function Run([string]$Name, [string[]]$ArgList) {
  Write-Host "== $Name"
  & ffmpeg -hide_banner -loglevel error -y @ArgList
  if ($LASTEXITCODE -ne 0) { throw "ffmpeg failed for $Name" }
}

$h264 = @('-c:v', 'libx264', '-preset', 'veryfast', '-movflags', '+faststart')

Run 'tiny-320x180.mp4' (@(
  '-f', 'lavfi', '-i', 'testsrc2=size=320x180:rate=10:duration=1',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=20:color=red:t=fill,drawbox=x=0:y=ih-20:w=iw:h=20:color=blue:t=fill',
  '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '28', '-pix_fmt', 'yuv420p',
  '-t', '1', (Join-Path $Out 'tiny-320x180.mp4')
))

$args720 = @(
  '-f', 'lavfi', '-i', 'testsrc2=size=1280x720:rate=30:duration=6',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=50:color=red:t=fill,drawbox=x=0:y=ih-50:w=iw:h=50:color=blue:t=fill'
) + $h264 + @('-crf', '23', '-pix_fmt', 'yuv420p', (Join-Path $Out 'clip-720p30.mp4'))
Run 'clip-720p30.mp4' $args720

$args1080 = @(
  '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=30:duration=8',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=80:color=red:t=fill,drawbox=x=0:y=ih-80:w=iw:h=80:color=blue:t=fill'
) + $h264 + @('-crf', '20', '-pix_fmt', 'yuv420p', (Join-Path $Out 'clip-1080p30.mp4'))
Run 'clip-1080p30.mp4' $args1080

$args1080p60 = @(
  '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=60:duration=6',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=80:color=red:t=fill,drawbox=x=0:y=ih-80:w=iw:h=80:color=blue:t=fill'
) + $h264 + @('-crf', '22', '-pix_fmt', 'yuv420p', (Join-Path $Out 'clip-1080p60.mp4'))
Run 'clip-1080p60.mp4' $args1080p60

$args1440 = @(
  '-f', 'lavfi', '-i', 'testsrc2=size=2560x1440:rate=30:duration=8',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=100:color=red:t=fill,drawbox=x=0:y=ih-100:w=iw:h=100:color=blue:t=fill'
) + $h264 + @('-crf', '22', '-pix_fmt', 'yuv420p', (Join-Path $Out 'clip-1440p30.mp4'))
Run 'clip-1440p30.mp4' $args1440

$args4k = @(
  '-f', 'lavfi', '-i', 'testsrc2=size=3840x2160:rate=30:duration=6',
  '-vf', 'drawbox=x=0:y=0:w=iw:h=140:color=red:t=fill,drawbox=x=0:y=ih-140:w=iw:h=140:color=blue:t=fill'
) + $h264 + @('-crf', '25', '-pix_fmt', 'yuv420p', (Join-Path $Out 'clip-4k30.mp4'))
Run 'clip-4k30.mp4' $args4k

$alphaFilter = "format=rgba,geq=r='X*255/W':g='Y*255/H':b='180':a='if(lt(hypot(X-640,Y-360),240),255,0)',format=yuva420p"
Run 'alpha-vp9-720p.webm' @(
  '-f', 'lavfi', '-i', 'color=c=black:s=1280x720:r=30:d=4',
  '-vf', $alphaFilter,
  '-c:v', 'libvpx-vp9', '-b:v', '2M', '-pix_fmt', 'yuva420p', '-auto-alt-ref', '0', '-lag-in-frames', '0', '-t', '4',
  (Join-Path $Out 'alpha-vp9-720p.webm')
)

$chromaFilter = "format=rgb24,geq=r='if(lt(hypot(X-(300+T*220),Y-450),170),245,0)':g='if(lt(hypot(X-(300+T*220),Y-450),170),245,177)':b='if(lt(hypot(X-(300+T*220),Y-450),170),250,64)'"
$argsChroma = @(
  '-f', 'lavfi', '-i', 'color=c=0x00b140:s=1920x1080:r=30:d=6',
  '-vf', $chromaFilter
) + $h264 + @('-crf', '18', '-pix_fmt', 'yuv420p', (Join-Path $Out 'chroma-green-1080p.mp4'))
Run 'chroma-green-1080p.mp4' $argsChroma

Run 'alpha-prores4444-640x360.mov' @(
  '-f', 'lavfi', '-i', 'color=c=black:s=640x360:r=30:d=2',
  '-vf', "format=rgba,geq=r='200':g='80':b='120':a='if(lt(hypot(X-320,Y-180),140),255,0)'",
  '-c:v', 'prores_ks', '-profile:v', '4444', '-pix_fmt', 'yuva444p10le', '-t', '2',
  (Join-Path $Out 'alpha-prores4444-640x360.mov')
)

Get-ChildItem $Out -File | Sort-Object Name | Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize

