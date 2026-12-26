#!/bin/bash
# Builds for iPhone and iPad, on a Mac with Xcode:
#   packaging/ios/build.sh OUTPUT.ipa            for devices, not signed
#   packaging/ios/build.sh OUTPUT.app simulator  for the simulator
#
# Apple only lets signed apps onto devices. Sign the .ipa with your own account,
# for example with Xcode or Sideloadly.
set -euo pipefail
mkdir -p "$(dirname "$1")"
output=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
target=aarch64-apple-ios
platform=iPhoneOS
if [ "${2:-}" = simulator ]; then
  target=aarch64-apple-ios-sim
  platform=iPhoneSimulator
fi
cd "$(dirname "$0")/../.."
rustup target add "$target"
export IPHONEOS_DEPLOYMENT_TARGET=15.0
cargo build --release --locked -p memories-app --bin memories --target "$target"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/Payload/Memories.app
mkdir -p "$app"
cp "target/$target/release/memories" "$app/memories"
cp packaging/ios/Info.plist "$app/Info.plist"
if [ -n "${MEMORIES_VERSION:-}" ]; then
  plutil -replace CFBundleShortVersionString -string "${MEMORIES_VERSION%%-*}" "$app/Info.plist"
  plutil -replace CFBundleVersion -string "${VERSION_CODE:-1}" "$app/Info.plist"
fi
plutil -insert CFBundleSupportedPlatforms -json "[\"$platform\"]" "$app/Info.plist"
rm -rf "$output"
if [ "${2:-}" = simulator ]; then
  codesign --force --sign - "$app"
  cp -R "$app" "$output"
else
  (cd "$work" && zip -qr "$output" Payload)
fi
du -sh "$output"
