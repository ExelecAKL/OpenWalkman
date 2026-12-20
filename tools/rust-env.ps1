# Prefer the workspace-local toolchain if present. A standard Rust installation works too.
$project = Split-Path -Parent $PSScriptRoot
$local = Join-Path $project '.tools'
if (Test-Path -LiteralPath "$local/cargo/bin/cargo.exe") {
    $env:RUSTUP_HOME = "$local/rustup"
    $env:CARGO_HOME = "$local/cargo"
    $env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
    $env:PATH = "$local/mingw64/bin;$env:CARGO_HOME/bin;$env:RUSTUP_HOME/toolchains/$env:RUSTUP_TOOLCHAIN/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained;$env:PATH"
}
