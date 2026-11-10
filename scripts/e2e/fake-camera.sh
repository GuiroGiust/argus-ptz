#!/usr/bin/env bash
set -euo pipefail

PORT="${1:-8090}"

# ffmpeg's -listen exits after each client disconnects, so restart it forever.
while true; do
  ffmpeg -hide_banner -loglevel error -re \
    -f lavfi -i testsrc=size=640x360:rate=15 \
    -f mpjpeg -q:v 5 -listen 1 "http://127.0.0.1:${PORT}/cam.mjpg" || true
done
