$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/rust-env.ps1"
cargo run --locked --manifest-path "$project/native/Cargo.toml" --bin wm-native -- @args
exit $LASTEXITCODE
