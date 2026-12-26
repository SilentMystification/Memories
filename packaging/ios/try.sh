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
finish() {
  echo "--- messages of the app"
  cat "$pictures/err.txt" || true
  echo "--- threads"
  head -c 12000 "$pictures/threads.txt" || true
  xcrun simctl spawn "$phone" log show --last 4m --style compact \
    --predicate 'process == "memories" AND messageType >= 16' | tail -30 || true
  find ~/Library/Logs/DiagnosticReports -name "memories*" -exec head -c 6000 {} \; || true
  xcrun simctl shutdown "$phone" || true
  "$(dirname "$0")/../print_pictures.sh" "$pictures"
}
trap finish EXIT
xcrun simctl install "$phone" "$app"
folder=$(xcrun simctl get_app_container "$phone" app.memories data)/Documents
mkdir -p "$folder"
# Some for the library of the Photos app, too.
cargo run --quiet -p memories-testkit --example make_library -- /tmp/library 12
find /tmp/library -type f -name '*.jpg' -print0 | xargs -0 xcrun simctl addmedia "$phone"
cargo run --quiet -p memories-testkit --example make_library -- "$folder/Camera" 60
# What a new user sees.
xcrun simctl launch "$phone" app.memories
# The first start on a slow computer can take long. One that hangs never gets there.
shows() { cargo run --quiet -p memories-testkit --example check_picture -- "$1"; }
for _ in $(seq 12); do
  sleep 5
  xcrun simctl io "$phone" screenshot "$pictures/0-question.png"
  if shows "$pictures/0-question.png"; then break; fi
done
xcrun simctl terminate "$phone" app.memories
# Nobody can tap here, so the answer is written down. The tool gives it in an old
# form, after which iOS asks for full access all the same.
xcrun simctl privacy "$phone" grant photos app.memories
# The question stays in front of everything, even without the app that asked.
xcrun simctl shutdown "$phone"
answers=~/Library/Developer/CoreSimulator/Devices/$phone/data/Library/TCC/TCC.db
sqlite3 "$answers" "UPDATE access SET auth_value = 2, auth_version = 2
  WHERE service = 'kTCCServicePhotos' AND client = 'app.memories';
  SELECT service, client, auth_value, auth_version FROM access
  WHERE client = 'app.memories';"
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone"
# The log is off otherwise, and it tells how many photos are shown.
SIMCTL_CHILD_MEMORIES_LOG=debug xcrun simctl launch --stdout="$pictures/out.txt" --stderr="$pictures/err.txt" "$phone" app.memories
sleep 25
xcrun simctl io "$phone" screenshot "$pictures/1-photos.png"
# What all threads are doing.
sample memories 1 -file "$pictures/threads.txt" > /dev/null || true
# Another app in front, and back.
xcrun simctl launch "$phone" com.apple.Preferences
sleep 3
process() { xcrun simctl spawn "$phone" launchctl list | grep app.memories | cut -f1 || true; }
first=$(process)
xcrun simctl launch "$phone" app.memories
sleep 5
xcrun simctl io "$phone" screenshot "$pictures/2-again.png"
second=$(process)
echo "process $first, then $second"
if [ -z "$first" ] || [ "$first" = - ] || [ "$first" != "$second" ]; then
  echo "the app has ended"
  exit 1
fi
# There are 60 in the folder. The others come from the Photos library.
# Without any number, the message below says so.
most=$(grep -oE '[0-9]+ photos$' "$pictures/err.txt" | cut -d' ' -f1 | sort -n | tail -1 || true)
echo "photos shown: ${most:-0}"
if [ "${most:-0}" -le 60 ]; then
  echo "photos are missing"
  exit 1
fi
cargo run --quiet -p memories-testkit --example check_picture -- "$pictures"/*.png
