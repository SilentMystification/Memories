#!/bin/bash
# Builds the app for Windows and Linux into dist/. Needs only Docker.
# Options are passed on to `docker build`.
set -euo pipefail
cd "$(dirname "$0")/../.."
DOCKER_BUILDKIT=1 docker build -f packaging/docker/Dockerfile -o dist "$@" .
ls -lh dist/windows/memories.exe dist/linux/memories
