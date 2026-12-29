#!/bin/bash
# Builds and runs all tests, with all test programs side by side: under a minute on a usual
# computer once they are built. `cargo test` runs one program after another, which takes
# several times as long.
#   packaging/test.sh            everything
#   packaging/test.sh viewer     only the test programs with these names
# Shows the output of what failed, and how long each of the slowest programs took.
set -uo pipefail
cd "$(dirname "$0")/.."

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
cargo test --workspace --no-run --message-format json-render-diagnostics > "$out/build" || exit 1

# One line for each program: its name, the folder of its crate, and the program.
sed -n '/"reason":"compiler-artifact"/{/"test":true}/{s/.*"manifest_path":"\([^"]*\)".*"target":{.*"name":"\([^"]*\)","src_path".*"executable":"\([^"]*\)".*/\2|\1|\3/p;};}' \
  "$out/build" | sed 's|\\\\|/|g' | tr -d '\r' > "$out/all"
if [ $# -gt 0 ]; then
  for name in "$@"; do grep "^$name|" "$out/all"; done > "$out/some"
  mv "$out/some" "$out/all"
elif [ "$(wc -l < "$out/all")" -lt 25 ]; then
  echo "the list of test programs is too short"; exit 1
fi
[ -s "$out/all" ] || { echo "there is no such test program"; exit 1; }
# The longest ones first, so that nothing waits for them in the end.
for name in viewer engine; do grep "^$name|" "$out/all"; done > "$out/list"
grep -vE '^(viewer|engine)\|' "$out/all" >> "$out/list"

run() {
  local number=$1 name manifest program start code=0
  IFS='|' read -r name manifest program < <(sed -n "${number}p" "$out/list")
  # Some tests look at what is in the folder for temporary files.
  mkdir -p "$out/tmp$number"
  local temp="$out/tmp$number"
  if command -v cygpath > /dev/null; then temp=$(cygpath -w "$temp"); program=$(cygpath -u "$program"); fi
  # These mostly wait: for the disk, for the graphics card and for each other.
  local threads=$((2 * $(getconf _NPROCESSORS_ONLN)))
  # Each of these has windows of its own, for which a small graphics card has no memory.
  if [ "$name" = viewer ] && [ $threads -gt 16 ]; then threads=16; fi
  case $name in viewer | engine) export RUST_TEST_THREADS=$threads ;; esac
  # One that hangs ends the run, where the system has a command for that.
  local limit=(); if command -v timeout > /dev/null; then limit=(timeout 900); fi
  start=$SECONDS
  (cd "${manifest%/Cargo.toml}" && TMPDIR=$temp TEMP=$temp TMP=$temp ${limit[@]+"${limit[@]}"} "$program") \
    > "$out/$number.log" 2>&1 || code=$?
  echo "$((SECONDS - start)) s  $name" >> "$out/times"
  rm -rf "$out/tmp$number"
  [ $code = 0 ] && return
  echo "$name" >> "$out/failed"
  { echo "=== $name failed ($code)"; cat "$out/$number.log"; } > "$out/$number.bad"
  cat "$out/$number.bad"
}
export -f run
export out

programs=$(($(getconf _NPROCESSORS_ONLN) * 3 / 8))
[ $programs -ge 2 ] || programs=2
SECONDS=0
seq "$(wc -l < "$out/list")" | xargs -P "$programs" -I{} bash -c 'run {}'
echo "--- the slowest:"; sort -rn "$out/times" | head -8
passed=$(cat "$out"/*.log | sed -n 's/^test result:.* \([0-9]*\) passed.*/\1/p' | awk '{n += $1} END {print n}')
echo "--- $passed tests passed in $SECONDS s"
if [ -e "$out/failed" ]; then echo "--- FAILED: $(sort "$out/failed" | tr '\n' ' ')"; exit 1; fi
