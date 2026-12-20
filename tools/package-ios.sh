#!/usr/bin/env bash
# Build and package WM Music for iOS (ARM64 .ipa) on macOS with Xcode & XcodeGen.
# Usage:
#   ./tools/package-ios.sh                # Unsigned .ipa (for AltStore / SideStore / Sideloadly / re-signing)
#   DEVELOPMENT_TEAM=XXXXXXXXXX ./tools/package-ios.sh   # Signed .ipa
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IOS_DIR="$ROOT/native/ios"
DIST_DIR="$ROOT/dist"
BUILD_DIR="$ROOT/native/target/ios-build"

mkdir -p "$DIST_DIR" "$BUILD_DIR"

echo "==> Building production ARM64 Rust static library (libwm_native.a)..."
rustup target add aarch64-apple-ios >/dev/null 2>&1 || true
(cd "$ROOT/native" && cargo rustc --locked --release --lib --target aarch64-apple-ios --crate-type staticlib)

echo "==> Generating Xcode project via XcodeGen..."
(cd "$IOS_DIR" && xcodegen generate)

if [[ -n "${DEVELOPMENT_TEAM:-}" ]]; then
    echo "==> Archiving signed iOS app (Team: $DEVELOPMENT_TEAM)..."
    xcodebuild \
        -project "$IOS_DIR/WMMusic.xcodeproj" \
        -scheme WMMusic \
        -configuration Release \
        -sdk iphoneos \
        -archivePath "$BUILD_DIR/WMMusic.xcarchive" \
        DEVELOPMENT_TEAM="$DEVELOPMENT_TEAM" \
        archive
    APP_PATH="$BUILD_DIR/WMMusic.xcarchive/Products/Applications/WMMusic.app"
else
    echo "==> Building unsigned ARM64 iOS app bundle..."
    xcodebuild \
        -project "$IOS_DIR/WMMusic.xcodeproj" \
        -scheme WMMusic \
        -configuration Release \
        -sdk iphoneos \
        -derivedDataPath "$BUILD_DIR/derived" \
        CODE_SIGNING_ALLOWED=NO \
        CODE_SIGNING_REQUIRED=NO \
        CODE_SIGN_IDENTITY="" \
        build
    APP_PATH="$BUILD_DIR/derived/Build/Products/Release-iphoneos/WMMusic.app"
fi

echo "==> Packaging Payload/WMMusic.app -> dist/WM-Music-iOS-arm64.ipa..."
rm -rf "$BUILD_DIR/Payload" "$DIST_DIR/WM-Music-iOS-arm64.ipa"
mkdir -p "$BUILD_DIR/Payload"
cp -R "$APP_PATH" "$BUILD_DIR/Payload/"
(cd "$BUILD_DIR" && zip -qry "$DIST_DIR/WM-Music-iOS-arm64.ipa" Payload)

ls -lh "$DIST_DIR/WM-Music-iOS-arm64.ipa"
echo "Done: $DIST_DIR/WM-Music-iOS-arm64.ipa"
