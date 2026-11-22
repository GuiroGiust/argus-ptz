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

# Ubuntu <= 24.04 and Debian 12 publish webkit2gtk-driver.
# Ubuntu 26.04+ and Debian 13+ publish webkitgtk-webdriver. Use whichever apt knows.
webkit_driver_pkg() {
  local pkg
  for pkg in webkit2gtk-driver webkitgtk-webdriver; do
    if apt-cache show "$pkg" >/dev/null 2>&1; then
      printf '%s\n' "$pkg"
      return 0
    fi
  done
  return 1
}

WEBKIT_DRIVER="$(webkit_driver_pkg || true)"
if [ -z "$WEBKIT_DRIVER" ]; then
  sudo apt-get update
  WEBKIT_DRIVER="$(webkit_driver_pkg || true)"
fi
if [ -z "$WEBKIT_DRIVER" ]; then
  echo "setup-box: apt has neither webkit2gtk-driver nor webkitgtk-webdriver" >&2
  exit 1
fi
echo "setup-box: webkit driver package=$WEBKIT_DRIVER"

if ! dpkg -s libwebkit2gtk-4.1-dev "$WEBKIT_DRIVER" >/dev/null 2>&1; then
  sudo apt-get update
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    pkg-config build-essential libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
    libxdo-dev libudev-dev "$WEBKIT_DRIVER" xvfb xauth ffmpeg
fi

if ! command -v tauri-driver >/dev/null 2>&1; then
  cargo +stable install tauri-driver --locked
fi

cd "$REPO_ROOT"
[ -d node_modules ] || npm ci

echo "setup-box: ok"
