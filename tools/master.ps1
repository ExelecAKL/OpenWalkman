$ErrorActionPreference = 'Stop'
rustc -O --cfg hires tools/render.rs -o target/master.exe
if ($LASTEXITCODE) { throw "Render build failed" }
& ./target/master.exe 0
if ($LASTEXITCODE) { throw "Render failed" }
ffmpeg -y -loglevel error -f f32le -ar 96000 -ac 2 -i target/master.pcm -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 -metadata title="Last Light" -metadata artist="Aoi Kisaragi" -metadata album="Blue Hour" native/assets/demo/0.flac
if ($LASTEXITCODE) { throw "Encoding failed" }
ffprobe -v error -show_streams native/assets/demo/0.flac

