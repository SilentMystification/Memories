#!/bin/bash
# Runs a part of all tests, so that several computers can share them:
#   packaging/test.sh PART OF
# The tests of the windows take longer than all others together. Part 0 is everything but
# them, and parts 1 to OF are equal shares of them. With `list` in place of the first word, it
# only says which tests of windows a part has.
set -euo pipefail
list=; if [ "$1" = list ]; then list=1; shift; fi
part=$1 of=$2

if [ "$part" = 0 ]; then
  [ -z "$list" ] || exit 0
  # All programs with tests, by name. Those that are new are in it without a change here.
  names=$(cargo metadata --no-deps --format-version 1 | tr -d '\r' \
    | jq -r '[.packages[].targets[] | select(.kind[0] == "test") | .name] | unique[]' \
    | tr -d '\r' | grep -vx viewer)
  tests=(); for name in $names; do tests+=(--test "$name"); done
  [ ${#tests[@]} -gt 10 ] || { echo "the list of tests is too short"; exit 1; }
  cargo test --workspace --no-fail-fast --lib --bins "${tests[@]}"
  exec cargo test --workspace --doc
fi

mapfile -t names < <(cargo test -q --workspace --test viewer -- --list | tr -d '\r' \
  | sed -n 's/: test$//p' | sort | awk -v part="$part" -v of="$of" 'NR % of == part % of')
[ ${#names[@]} -gt 0 ] || { echo "there is no test in this part"; exit 1; }
if [ -n "$list" ]; then printf '%s\n' "${names[@]}"; exit; fi
exec cargo test --workspace --test viewer -- --exact "${names[@]}"
