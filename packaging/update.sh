#!/usr/bin/env bash
# Packs the program for its updater: update.sh <name>, such as linux-x64. Makes
# update-<name>.gz, and a text beside it with the SHA-256 and the number of bytes of that.
set -euo pipefail
name=$1
program=target/release/memories
[ -f "$program" ] || program=target/release/memories.exe
file=update-$name.gz
gzip -9 -n -c "$program" > "$file"
if command -v sha256sum > /dev/null; then
  hash=$(sha256sum < "$file" | cut -d' ' -f1)
else
  hash=$(shasum -a 256 < "$file" | cut -d' ' -f1)
fi
echo "$hash $(wc -c < "$file" | tr -d ' ')" > "$file.txt"
cat "$file.txt"
