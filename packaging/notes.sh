#!/bin/bash
# The notes of a version, from CHANGES.md: a summary, and what the version before did not have.
#   packaging/notes.sh TAG        the notes since the version with that tag
#   packaging/notes.sh TAG check  fails if there are none, or if a line is too long
# Without any new line, the notes are the titles of the commits.
set -euo pipefail
cd "$(dirname "$0")/.."
before=${1:?the tag of the version before}
old=$(git show "$before:CHANGES.md" 2> /dev/null | tr -d '\r' || true)

part() { sed -n "/^## $1\$/,/^## /{/^##/d;/^\$/d;p;}" | tr -d '\r'; }
new() { part "$1" < CHANGES.md | grep '^- ' | grep -vxF -f <(part "$1" <<< "$old"; echo "-") || true; }
summary=$(part Summary < CHANGES.md)
features=$(new Features) fixes=$(new Fixes)

if [ "${2:-}" = check ]; then
  if [ -z "$features$fixes" ]; then
    echo "::error::CHANGES.md has no line about what is new since $before."
    exit 1
  fi
  long=$(printf '%s\n%s\n' "$features" "$fixes" | awk 'NF > 26 || /;/')
  if [ -n "$long" ]; then
    echo "::error::Lines of CHANGES.md have more than 25 words or a semicolon: $long"
    exit 1
  fi
  exit 0
fi

if [ -n "$features$fixes" ]; then
  # An old summary is about the version before.
  if [ "$summary" != "$(part Summary <<< "$old")" ]; then printf '%s\n\n' "$summary"; fi
  if [ -n "$features" ]; then printf '**New**\n%s\n\n' "$features"; fi
  if [ -n "$fixes" ]; then printf '**Corrected**\n%s\n\n' "$fixes"; fi
else
  echo "::warning::CHANGES.md says nothing about this version" >&2
  git log --no-merges --format='- %s' "$before..HEAD"
  echo
fi
