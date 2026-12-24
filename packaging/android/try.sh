#!/bin/bash
# Installs an APK on an emulated phone, gives it photos, and takes pictures of the
# screen: packaging/android/try.sh APP.apk DIRECTORY
#
# Fails if the app does not start or ends by itself.
set -euo pipefail
apk=$(realpath "$1")
mkdir -p "$2"
pictures=$(realpath "$2")
cd "$(dirname "$0")/../.."
export PATH=$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$(ls -d "$ANDROID_HOME"/cmdline-tools/*/bin | tail -1):$PATH
# Nothing here takes longer, unless something hangs.
adb() { timeout 90 adb "$@"; }
image="system-images;android-34;default;x86_64"
# So that the log shows where time goes.
PS4='+ $(date +%T) '
set -x
# A server started later would keep the output of this script open.
adb start-server > /dev/null 2>&1
sudo chmod 666 /dev/kvm || true
# `yes` fails when nobody listens any more.
(set +o pipefail; yes | sdkmanager --install "$image" emulator platform-tools > /dev/null)
echo no | avdmanager create avd --force --name phone --package "$image" --device pixel_6 > /dev/null
emulator -avd phone -no-window -no-audio -no-boot-anim -no-snapshot -gpu swiftshader_indirect \
  > "$pictures/emulator.txt" 2>&1 &
finish() {
  set +x
  adb logcat -d -t 3000 > "$pictures/log.txt" || true
  adb emu kill || true
  echo "--- messages of the app"
  grep -E "Memories|app.memories|DEBUG|AndroidRuntime|libc  " "$pictures/log.txt" | tail -60 || true
  packaging/print_pictures.sh "$pictures"
}
trap finish EXIT
command timeout 300 adb wait-for-device shell 'until [ "$(getprop sys.boot_completed)" = 1 ]; do sleep 2; done'

# Synthetic photos, where a camera would put them.
cargo run --quiet -p memories-testkit --example make_library -- /tmp/phone-photos 60
adb push /tmp/phone-photos /sdcard/DCIM/Camera > /dev/null
adb shell "content call --uri content://media --method scan_volume --arg external_primary" > /dev/null
adb install "$apk"
start() { adb shell am start -n app.memories/android.app.NativeActivity; }
picture() { adb exec-out screencap -p > "$pictures/$1.png"; }
running() { adb shell pidof app.memories > /dev/null || { echo "the app has ended ($1)"; exit 1; }; }
start
sleep 8
picture 1-question
running "at the start"
adb shell pm grant app.memories android.permission.READ_MEDIA_IMAGES
adb shell am force-stop app.memories
start
sleep 25
picture 2-photos
running "with photos"
# Another app in front, and back: the surface is lost in between.
adb shell input keyevent HOME
sleep 3
start
sleep 5
picture 3-again
running "after coming back"
size=$(adb shell wm size | grep -oE '[0-9]+x[0-9]+' | tail -1)
adb shell input swipe $((${size%x*} / 2)) $((${size#*x} / 2)) $((${size%x*} / 2)) $((${size#*x} / 2)) 900
sleep 2
picture 4-menu
running "after a long press"
cargo run --quiet -p memories-testkit --example check_picture -- "$pictures"/[2-4]*.png
