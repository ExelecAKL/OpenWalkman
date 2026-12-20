# Encode the native renderer's scripted, silent capture. Playback tests run separately.
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$dir = "$project/test-results/motion"
$resolution = (Get-Content -LiteralPath "$dir/size.txt" -Raw).Trim()
$source = "$dir/frames.rgba"
if ($resolution -notmatch '^(\d+)x(\d+)$') { throw 'Unexpected capture size' }
$bytes = [long]$Matches[1]*[long]$Matches[2]*4
$frames = (Get-Item -LiteralPath $source).Length / $bytes
Write-Output "$frames native frames at $resolution"
if ($frames -lt 190 -or $frames -ne [int]$frames) { throw 'Incomplete motion capture' }
$inputs = @('-v','error','-y','-f','rawvideo','-pixel_format','rgba','-video_size',$resolution,'-framerate','30','-i',$source)
ffmpeg @inputs -vf 'pad=ceil(iw/2)*2:ceil(ih/2)*2' -an -c:v libx264 -pix_fmt yuv420p -crf 15 -movflags +faststart "$project/dist/WM-Music-preview.mp4"
if ($LASTEXITCODE) { throw 'Movie export failed' }
ffmpeg @inputs -vf 'select=eq(n\,90)' -frames:v 1 "$project/test-results/gold-lyrics.png"
if ($LASTEXITCODE) { throw 'Frame export failed' }
ffprobe -v error -select_streams v:0 -show_entries stream=width,height,duration,nb_frames -of default=nw=1 "$project/dist/WM-Music-preview.mp4"
