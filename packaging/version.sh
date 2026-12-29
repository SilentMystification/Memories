#!/bin/bash
# Which version a build on GitHub is, from the versions that are there already:
#   packaging/version.sh release      0.5.0    the second number goes on with each release
#   packaging/version.sh beta         0.4.1    the third number goes on with each beta
#   packaging/version.sh alpha 57     0.4.1-57 on the way to that beta, build 57
# So each one counts as newer than those before it. The first two numbers in Cargo.toml are
# used once they are higher than those of all versions, as for 1.0.
set -euo pipefail
cd "$(dirname "$0")/.."

last=$({ echo 0.0.0; git ls-remote --tags --refs origin 'v*' \
  | sed -n 's|.*refs/tags/v\([0-9]*\.[0-9]*\.[0-9]*\)$|\1|p'; } | sort -V | tail -1)
IFS=. read -r major minor patch <<< "$last"
line=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\)\..*/\1/p' Cargo.toml | head -1)
if [ "${line:?}" != "$major.$minor" ] \
  && [ "$(printf '%s\n' "$line" "$major.$minor" | sort -V | tail -1)" = "$line" ]; then
  release=$line.0 beta=$line.1
else
  release=$major.$((minor + 1)).0 beta=$major.$minor.$((patch + 1))
fi
case ${1:?} in
  release) echo "$release" ;;
  beta) echo "$beta" ;;
  alpha) echo "$beta-${2:?}" ;;
  *) exit 1 ;;
esac
