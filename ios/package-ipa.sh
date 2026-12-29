#!/usr/bin/env bash
# package-ipa.sh — Build the unsigned device .ipa for SideStore/AltStore
#
# SideStore and AltStore re-sign the .ipa on-device with the user's own
# free Apple ID, so this pipeline never involves an Apple account: the
# build is unsigned (CODE_SIGNING_ALLOWED=NO) end to end.
#
# Usage: ./package-ipa.sh
# Output: ios/dist/Hushroom.ipa plus the sha256/size AltStore needs.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export IPHONEOS_DEPLOYMENT_TARGET=16.0

cd "$SCRIPT_DIR"

echo "▸ cargo build --target aarch64-apple-ios (release)"
(cd "$REPO_ROOT/crates/hushroom-ios" && cargo build --lib --target aarch64-apple-ios --release --features voice)

echo "▸ xcodegen"
xcodegen generate --spec project.yml

echo "▸ xcodebuild (Release, unsigned)"
xcodebuild \
    -project Hushroom.xcodeproj \
    -scheme Hushroom \
    -configuration Release \
    -destination "generic/platform=iOS" \
    -derivedDataPath build \
    CODE_SIGNING_ALLOWED=NO \
    CODE_SIGN_STYLE=Manual \
    build

app_path="build/Build/Products/Release-iphoneos/Hushroom.app"
if [ ! -d "$app_path" ]; then
    echo "✘ Hushroom.app not found in build products" >&2
    exit 1
fi

echo "▸ packaging Payload → ipa"
rm -rf dist
mkdir -p dist/Payload
cp -R "$app_path" dist/Payload/
(cd dist && zip -qry Hushroom.ipa Payload && rm -rf Payload)

size=$(stat -f %z dist/Hushroom.ipa)
sha=$(shasum -a 256 dist/Hushroom.ipa | awk '{print $1}')
echo "▸ dist/Hushroom.ipa"
echo "  size:   $size"
echo "  sha256: $sha"
