#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

# Box proxy returns 500 for plain http; switch Debian sources to https.
SOURCES="/etc/apt/sources.list.d/debian.sources"
if [ -f "$SOURCES" ] && grep -q 'http://deb.debian.org' "$SOURCES"; then
  if [ ! -f "${SOURCES}.bak-http" ]; then
    sudo cp "$SOURCES" "${SOURCES}.bak-http"
  fi
  sudo sed -i \
    -e 's#http://deb.debian.org/debian-security#https://security.debian.org/debian-security#g' \
    -e 's#http://deb.debian.org/debian#https://cdn-aws.deb.debian.org/debian#g' \
    "$SOURCES"
fi

if ! dpkg -s libwebkit2gtk-4.1-dev webkit2gtk-driver >/dev/null 2>&1; then
  sudo apt-get update
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    pkg-config build-essential libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
    libxdo-dev libudev-dev webkit2gtk-driver xvfb xauth ffmpeg
fi

if ! command -v tauri-driver >/dev/null 2>&1; then
  cargo +stable install tauri-driver --locked
fi

cd "$REPO_ROOT"
[ -d node_modules ] || npm ci

echo "setup-box: ok"
