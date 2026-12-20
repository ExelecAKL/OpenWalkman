$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force 'native/assets/demo','target' | Out-Null
rustc -O tools/render.rs -o target/composer.exe
if ($LASTEXITCODE) { throw "Composer build failed" }
if (!(Test-Path native/assets/demo/0.flac)) { & ./tools/master.ps1 }
1..9 | ForEach-Object {
    $index = $_
    & ./target/composer.exe $index
    if ($LASTEXITCODE) { throw 'Render failed' }
    $dest = "native/assets/demo/$index.flac"
    ffmpeg -y -loglevel error -f s16le -ar 44100 -ac 2 -i target/mix.pcm -c:a flac $dest
    if ($LASTEXITCODE) { throw "Encoding failed" }
    ffprobe -v error -show_entries format=duration -of csv=p=0 $dest
}

