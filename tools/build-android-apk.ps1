$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$local = "$root\.tools"
$sdk = "$local\android"
$javaHome = 'C:\Users\Exelec\AppData\Local\Programs\AndroidTools\jdk-21.0.13.1+2'

$env:RUSTUP_HOME = "$local\rustup"
$env:CARGO_HOME = "$local\cargo"
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
$env:JAVA_HOME = $javaHome
$env:ANDROID_HOME = $sdk
$env:ANDROID_NDK_ROOT = "$sdk\ndk\27.2.12479018"
$env:ANDROID_USER_HOME = "$sdk\.android"
$env:CARGO_APK_RELEASE_KEYSTORE = "$sdk\wm-music-release.keystore"
$env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD = 'wmmusic2026'
$env:PATH = "$javaHome\bin;$sdk\build-tools\35.0.0;$local\mingw64\bin;$env:CARGO_HOME\bin;$env:RUSTUP_HOME\toolchains\$env:RUSTUP_TOOLCHAIN\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:PATH"

$aapt2 = "$sdk\build-tools\35.0.0\aapt2.exe"
$d8 = "$sdk\build-tools\35.0.0\d8.bat"
$zipalign = "$sdk\build-tools\35.0.0\zipalign.exe"
$apksigner = "$sdk\build-tools\35.0.0\apksigner.bat"
$androidJar = "$sdk\platforms\android-35\android.jar"

$work = "$root\native\target\android-build"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force -Path "$work\gen", "$work\classes", "$work\dex" | Out-Null

Write-Output "=== 1. Compiling & linking Android resources, widgets, and manifest (aapt2) ==="
& $aapt2 compile --dir "$root\native\res" -o "$work\res.zip"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $aapt2 link `
    -I $androidJar `
    --manifest "$root\native\android\AndroidManifest.xml" `
    -A "$root\native\assets-android" `
    -R "$work\res.zip" `
    --java "$work\gen" `
    --auto-add-overlay `
    -o "$work\linked.apk"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Output "=== 2. Compiling Java sources (Activity, MediaService, Widgets, ApkProvider) -> classes.dex ==="
$javaFiles = @(
    "$work\gen\app\wm\nativeplayer\R.java",
    "$root\native\android\WmActivity.java",
    "$root\native\android\WmMediaService.java",
    "$root\native\android\WmMediaButtonReceiver.java",
    "$root\native\android\WmCassetteWidget.java",
    "$root\native\android\WmStandardWidget.java",
    "$root\native\android\WmApkProvider.java",
    "$root\native\android\WmDsdAudioTrack.java"
)
& "$javaHome\bin\javac.exe" --release 11 -cp $androidJar -d "$work\classes" @javaFiles
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$classFiles = Get-ChildItem "$work\classes" -Recurse -Filter "*.class" | ForEach-Object { $_.FullName }
& $d8 --min-api 26 --lib $androidJar --output "$work\dex" @classFiles
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Output "=== 3. Building Rust libwm_native.so (aarch64-linux-android release) ==="
Push-Location "$root\native"
try {
    cargo apk build --lib --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}

$cargoApk = "$root\native\target\release\apk\Walkman-unaligned.apk"
if (-not (Test-Path $cargoApk)) { $cargoApk = "$root\native\target\release\apk\Walkman.apk" }
if (-not (Test-Path $cargoApk)) { $cargoApk = "$root\native\target\release\apk\WM-Music.apk" }
if (-not (Test-Path $cargoApk)) { throw "Could not find cargo-apk output APK for native libraries." }

Write-Output "=== 4. Merging linked APK + native libs + classes.dex, zipaligning, and signing ==="
$mergedApk = "$work\Walkman-merged.apk"
$outApk = "$root\dist\Walkman-Android-arm64.apk"
New-Item -ItemType Directory -Force -Path "$root\dist" | Out-Null

python -c "
import zipfile, sys
linked, cargo_apk, dex, dst = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
uncompressed_exts = ('.so', '.arsc', '.dex', '.png', '.webp', '.jpg', '.jpeg')
with zipfile.ZipFile(linked, 'r') as zlink, zipfile.ZipFile(cargo_apk, 'r') as zso, zipfile.ZipFile(dst, 'w') as zout:
    seen = set()
    for info in zlink.infolist():
        if info.filename == 'classes.dex' or info.filename.startswith('META-INF/') or info.filename.startswith('lib/'):
            continue
        data = zlink.read(info.filename)
        zi = zipfile.ZipInfo(info.filename)
        if info.filename.lower().endswith(uncompressed_exts) or info.compress_type == zipfile.ZIP_STORED:
            zi.compress_type = zipfile.ZIP_STORED
        else:
            zi.compress_type = zipfile.ZIP_DEFLATED
        zout.writestr(zi, data)
        seen.add(info.filename)
    for info in zso.infolist():
        if info.filename.startswith('lib/') and info.filename.endswith('.so') and info.filename not in seen:
            data = zso.read(info.filename)
            zi = zipfile.ZipInfo(info.filename)
            zi.compress_type = zipfile.ZIP_STORED
            zout.writestr(zi, data)
            seen.add(info.filename)
    dex_bytes = open(dex, 'rb').read()
    zi = zipfile.ZipInfo('classes.dex')
    zi.compress_type = zipfile.ZIP_STORED
    zout.writestr(zi, dex_bytes)
" "$work\linked.apk" $cargoApk "$work\dex\classes.dex" $mergedApk
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $zipalign -p -f 4 $mergedApk $outApk
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $zipalign -c -p 4 $outApk
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $apksigner sign `
    --v1-signing-enabled true `
    --v2-signing-enabled true `
    --v3-signing-enabled true `
    --ks "$sdk\wm-music-release.keystore" `
    --ks-key-alias wmmusic `
    --ks-pass pass:wmmusic2026 `
    --key-pass pass:wmmusic2026 `
    --out $outApk `
    $outApk
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Output "=== 5. Verifying APK signature, alignment, manifest components, and contents ==="
& $apksigner verify --verbose $outApk
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$item = Get-Item $outApk
Write-Output ("APK Size: {0:N2} MB ({1} bytes)" -f ($item.Length / 1MB), $item.Length)
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($outApk)
$hasDex = ($zip.Entries | Where-Object { $_.FullName -eq 'classes.dex' }).Count
$demos = ($zip.Entries | Where-Object { $_.FullName -match 'assets/(demo|art)/' }).Count
$uiCount = ($zip.Entries | Where-Object { $_.FullName -like 'assets/ui/*' }).Count
$devCount = ($zip.Entries | Where-Object { $_.FullName -like 'assets/devices/*' }).Count
$libs = ($zip.Entries | Where-Object { $_.FullName -like 'lib/*' } | ForEach-Object { "$($_.FullName) ($([math]::Round($_.Length/1MB,2)) MB)" }) -join ', '
$zip.Dispose()
Write-Output "classes.dex count: $hasDex | Demos: $demos | UI assets: $uiCount | Device renders+index: $devCount"
Write-Output "Native libs: $libs"
& $aapt2 dump badging $outApk | Select-String "package:|sdkVersion:|targetSdkVersion:|launchable-activity:|uses-permission:"
& $aapt2 dump xmltree $outApk --file AndroidManifest.xml | Select-String "WmActivity|WmMediaService|WmCassetteWidget|WmStandardWidget|WmApkProvider|windowSoftInputMode|foregroundServiceType|alwaysRetainTaskState|stopWithTask"
