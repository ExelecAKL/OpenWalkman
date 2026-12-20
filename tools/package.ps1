param([switch]$Release, [switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
. "$PSScriptRoot/rust-env.ps1"
$profile = 'debug'
$flags = @()
if ($Release) { $profile = 'release'; $flags = @('--release') }
if (!$SkipBuild) {
    cargo build --offline --manifest-path "$project/native/Cargo.toml" --bin wm-native @flags
    if ($LASTEXITCODE) { throw 'Could not build Walkman' }
}
$folder = Join-Path $project 'dist/Walkman'
$binary = "$project/native/target/$profile/wm-native.exe"
if (Test-Path -LiteralPath $folder) {
    Remove-Item -LiteralPath $folder -Recurse -Force
}
New-Item -ItemType Directory -Path $folder -Force | Out-Null
Copy-Item -LiteralPath $binary -Destination "$folder/Walkman.exe" -Force
Copy-Item -LiteralPath "$project/native/assets" -Destination $folder -Recurse -Force
# Exclude local synthetic demo tracks & demo art from distribution packages
Remove-Item -LiteralPath "$folder/assets/demo","$folder/assets/art" -Recurse -Force -ErrorAction SilentlyContinue
Copy-Item -LiteralPath "$project/README.md","$project/docs" -Destination $folder -Recurse -Force
if ((Get-FileHash -LiteralPath "$folder/Walkman.exe").Hash -ne (Get-FileHash -LiteralPath $binary).Hash) {
    throw 'Executable verification failed'
}
$zip = "$project/dist/Walkman-Windows-x64.zip"
Compress-Archive -LiteralPath $folder -DestinationPath $zip -CompressionLevel Fastest -Force
Get-Item -LiteralPath "$folder/Walkman.exe",$zip | Select-Object FullName,Length
