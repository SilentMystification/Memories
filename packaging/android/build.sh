#!/bin/bash
# Builds an APK: packaging/android/build.sh OUTPUT.apk [ABI...]
#
# Needs the Android SDK with build tools, a platform and the NDK, in
# ANDROID_HOME. ABIs are arm64-v8a (phones) and x86_64 (emulator).
#
# Signed with the key in ANDROID_KEYSTORE (file) and ANDROID_KEYSTORE_PASSWORD
# if they are set. Otherwise a new key is made every time, and Android refuses to
# install such a build over an older one.
set -euo pipefail
output=$(realpath -m "$1")
shift
abis=("$@")
[ ${#abis[@]} -gt 0 ] || abis=(arm64-v8a)
cd "$(dirname "$0")/../.."

newest() { ls -d "$1"/* | sort -V | tail -1; }
sdk=${ANDROID_HOME:?the Android SDK}
ndk=${ANDROID_NDK_HOME:-$(newest "$sdk/ndk")}
tools=$(newest "$sdk/build-tools")
platform=$(newest "$sdk/platforms")
compilers=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin)
api=26

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for abi in "${abis[@]}"; do
  case $abi in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *) echo "unknown ABI $abi" >&2; exit 1 ;;
  esac
  rustup target add "$target"
  name=${target//-/_}
  export "CC_$name=$compilers/$target$api-clang"
  export "AR_$name=$compilers/llvm-ar"
  export "CARGO_TARGET_${name^^}_LINKER=$compilers/$target$api-clang"
  # Newer phones have memory pages of 16 KB.
  export "CARGO_TARGET_${name^^}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384"
  cargo rustc --release --locked -p memories-app --lib --crate-type cdylib --target "$target"
  mkdir -p "$work/lib/$abi"
  cp "target/$target/release/libmemories_app.so" "$work/lib/$abi/"
done

"$tools/aapt2" link -o "$work/app.apk" -I "$platform/android.jar" \
  --manifest packaging/android/AndroidManifest.xml \
  --version-code "${VERSION_CODE:-1}" --version-name "${VERSION_NAME:-0.1.0}"
(cd "$work" && zip -qr app.apk lib)
"$tools/zipalign" -P 16 -f 4 "$work/app.apk" "$work/aligned.apk"
if [ -n "${ANDROID_KEYSTORE:-}" ]; then
  key=$ANDROID_KEYSTORE
  export password=$ANDROID_KEYSTORE_PASSWORD
else
  key=$work/key
  export password=temporary
  keytool -genkeypair -keystore "$key" -storepass "$password" -keyalg RSA \
    -keysize 2048 -validity 10000 -alias memories -dname "CN=Memories" 2> /dev/null
fi
"$tools/apksigner" sign --ks "$key" --ks-pass env:password --out "$output" "$work/aligned.apk"
ls -lh "$output"
