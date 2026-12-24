#!/bin/bash
# Prints small versions of the pictures in a directory as text, so that they can
# be seen in the log of a CI job: packaging/print_pictures.sh DIRECTORY
set -euo pipefail
for picture in "$1"/*.png; do
  [ -e "$picture" ] || exit 0
  small=$(mktemp).jpg
  if command -v sips > /dev/null; then
    sips -Z 900 -s format jpeg -s formatOptions 60 "$picture" --out "$small" > /dev/null
  else
    convert "$picture" -resize 900x900 -quality 60 "$small"
  fi
  echo "::group::$(basename "$picture") as base64"
  base64 < "$small" | tr -d '\n' | fold -w 200
  echo
  echo "::endgroup::"
done
