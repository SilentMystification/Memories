#!/bin/bash
# Makes the quick build to try something: target/quick/memories (.exe). No tests.
# Works also in a shell that does not know where cargo is. Windows cannot replace a program
# that is open: then this waits until it is closed, and never closes it.
set -uo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo > /dev/null; then
  PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
  command -v cargo > /dev/null || { echo "cargo is not installed: see docs/building.md"; exit 1; }
fi
# Without these, a setting of the shell would put the program somewhere else.
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET

program=target/quick/memories
case $(uname -s) in MINGW* | MSYS* | CYGWIN*) program=$program.exe ;; esac

# Opening for writing fails while the program runs. It changes nothing.
in_use() { [ -e "$program" ] && ! (: >> "$program") 2> /dev/null; }
build() { cargo build --profile quick -p memories-app; }

if ! build; then
  in_use || exit 1
  echo "--- Memories is open, so $program cannot be replaced. Close it: the build then finishes by itself."
  for ((n = 0; n < 1800; n++)); do in_use || break; sleep 1; done
  in_use && { echo "--- Memories is still open. Close it and run this again."; exit 1; }
  build || exit 1
fi
echo "--- ready: $program, $(git describe --always --dirty --exclude '*')"
