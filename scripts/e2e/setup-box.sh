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
# Ubuntu 26.04+ and Debian 13+ publish webkitgtk-webdriver. The runner image's
# apt cache can still name the old package after it has no install candidate, so
# refresh the index before apt-cache show and skip a candidate of "(none)".
webkit_driver_pkg() {
  local pkg candidate
  for pkg in webkit2gtk-driver webkitgtk-webdriver; do
    apt-cache show "$pkg" >/dev/null 2>&1 || continue
    candidate="$(apt-cache policy "$pkg" | awk '/Candidate:/ { print $2; exit }')"
    if [ -n "$candidate" ] && [ "$candidate" != "(none)" ]; then
      printf '%s\n' "$pkg"
      return 0
    fi
  done
  return 1
}

installed_webkit_driver() {
  local pkg
  for pkg in webkit2gtk-driver webkitgtk-webdriver; do
    if dpkg -s "$pkg" >/dev/null 2>&1; then
      printf '%s\n' "$pkg"
      return 0
    fi
  done
  return 1
}

WEBKIT_DRIVER="$(installed_webkit_driver || true)"
if [ -z "$WEBKIT_DRIVER" ] || ! dpkg -s libwebkit2gtk-4.1-dev >/dev/null 2>&1; then
  sudo apt-get update
  if [ -z "$WEBKIT_DRIVER" ]; then
    WEBKIT_DRIVER="$(webkit_driver_pkg || true)"
  fi
  if [ -z "$WEBKIT_DRIVER" ]; then
    echo "setup-box: apt has neither webkit2gtk-driver nor webkitgtk-webdriver" >&2
    exit 1
  fi
  echo "setup-box: webkit driver package=$WEBKIT_DRIVER"
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    pkg-config build-essential libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
    libxdo-dev libudev-dev "$WEBKIT_DRIVER" xvfb xauth ffmpeg
else
  echo "setup-box: webkit driver package=$WEBKIT_DRIVER"
fi

if ! command -v tauri-driver >/dev/null 2>&1; then
  cargo +stable install tauri-driver --locked
fi

cd "$REPO_ROOT"
[ -d node_modules ] || npm ci

echo "setup-box: ok"
