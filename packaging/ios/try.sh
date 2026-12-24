#!/bin/bash
# Starts the app in the iPhone simulator with some photos, and takes pictures of
# the screen: packaging/ios/try.sh Memories.app DIRECTORY
#
# Fails if the app does not start or ends by itself.
set -euo pipefail
app=$1
mkdir -p "$2"
pictures=$(cd "$2" && pwd)
phone=$(xcrun simctl list devices available | grep -E "^ +iPhone" | tail -1 | grep -oE "[0-9A-F-]{36}")
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone"
trap 'xcrun simctl shutdown "$phone" || true' EXIT
xcrun simctl install "$phone" "$app"
folder=$(xcrun simctl get_app_container "$phone" app.memories data)/Documents
mkdir -p "$folder"
cargo run --quiet -p memories-testkit --example make_library -- "$folder/Camera" 60
xcrun simctl launch --stdout="$pictures/out.txt" --stderr="$pictures/err.txt" "$phone" app.memories
sleep 25
xcrun simctl io "$phone" screenshot "$pictures/1-photos.png"
# Another app in front, and back.
xcrun simctl launch "$phone" com.apple.Preferences
sleep 3
first=$(xcrun simctl spawn "$phone" launchctl list | grep app.memories | cut -f1)
xcrun simctl launch "$phone" app.memories
sleep 5
xcrun simctl io "$phone" screenshot "$pictures/2-again.png"
second=$(xcrun simctl spawn "$phone" launchctl list | grep app.memories | cut -f1)
cat "$pictures/err.txt"
if [ "$first" = - ] || [ "$first" != "$second" ]; then
  echo "the app has ended"
  exit 1
fi
