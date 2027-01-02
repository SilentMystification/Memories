#!/bin/bash
# Builds and runs all tests: the two largest programs first, which keep all processors busy
# on their own, then the others side by side. More at a time only makes each of them slower.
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
# These two come first and alone.
for name in viewer engine; do grep "^$name|" "$out/all"; done > "$out/list"
grep -vE '^(viewer|engine)\|' "$out/all" >> "$out/list"

run() {
  local number=$1 name manifest program start code=0
  IFS='|' read -r name manifest program < <(sed -n "${number}p" "$out/list")
  # Some tests look at what is in the folder for temporary files.
  mkdir -p "$out/tmp$number"
  local temp="$out/tmp$number"
  if command -v cygpath > /dev/null; then temp=$(cygpath -w "$temp"); program=$(cygpath -u "$program"); fi
  local threads; threads=$(getconf _NPROCESSORS_ONLN)
  # Each of these has windows of its own, for which a small graphics card has no memory.
  if [ "$name" = viewer ] && [ $threads -gt 16 ]; then threads=16; fi
  case $name in viewer | engine) export RUST_TEST_THREADS=$threads ;; esac
  # One that hangs ends the run, where the system has a command for that. All of them together
  # take less than a minute, but not on the computers of GitHub.
  local limit=(); if command -v timeout > /dev/null; then limit=(timeout "$([ -n "${CI:-}" ] && echo 900 || echo 60)"); fi
  start=$SECONDS
  (cd "${manifest%/Cargo.toml}" && TMPDIR=$temp TEMP=$temp TMP=$temp ${limit[@]+"${limit[@]}"} "$program") \
    > "$out/$number.log" 2>&1 || code=$?
  echo "$((SECONDS - start)) s  $name" >> "$out/times"
  rm -rf "$out/tmp$number"
  [ $code = 0 ] && return
  echo "$name" >> "$out/failed"
  { echo "=== $name failed ($code)"; cat "$out/$number.log"; } > "$out/$number.bad"
  cat "$out/$number.bad"
  # On GitHub, the log can only be read by who has signed in. This can be read by all.
  if [ -n "${GITHUB_ACTIONS:-}" ]; then
    local why; why=$(grep -aE -A4 "panicked at|^error|SIG|signal" "$out/$number.log" | tail -c 3000)
    why=${why:-$(tail -n 30 "$out/$number.log" | tail -c 3000)}
    why=${why//'%'/%25}; why=${why//$'\r'/}; why=${why//$'\n'/%0A}
    echo "::error title=$name failed ($code)::$why"
  fi
}
export -f run
export out

programs=$(($(getconf _NPROCESSORS_ONLN) * 3 / 8))
[ $programs -ge 2 ] || programs=2
SECONDS=0
alone=$(grep -cE '^(viewer|engine)\|' "$out/list")
for ((n = 1; n <= alone; n++)); do run $n; done
seq $((alone + 1)) "$(wc -l < "$out/list")" | xargs -r -P "$programs" -I{} bash -c 'run {}'
echo "--- the slowest:"; sort -rn "$out/times" | head -8
passed=$(cat "$out"/*.log | sed -n 's/^test result:.* \([0-9]*\) passed.*/\1/p' | awk '{n += $1} END {print n}')
echo "--- $passed tests passed in $SECONDS s"
if [ -e "$out/failed" ]; then echo "--- FAILED: $(sort "$out/failed" | tr '\n' ' ')"; exit 1; fi
