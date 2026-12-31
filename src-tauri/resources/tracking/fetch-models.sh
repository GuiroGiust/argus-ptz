#!/usr/bin/env bash
# Download Apache-2.0 tracking ONNX weights and verify SHA-256.
# Does not install onnxruntime or DirectML libraries.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
DEST="$ROOT/models"
mkdir -p "$DEST"

fetch() {
  local url="$1"
  local out="$2"
  local sha="$3"
  local tmp
  tmp="$(mktemp)"
  echo "Downloading $out"
  curl -fsSL "$url" -o "$tmp"
  echo "$sha  $tmp" | sha256sum -c -
  mv "$tmp" "$DEST/$out"
}

fetch \
  "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx" \
  "yolox_tiny.onnx" \
  "427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7"

fetch \
  "https://github.com/RangiLyu/nanodet/releases/download/v1.0.0-alpha-1/nanodet-plus-m_416.onnx" \
  "nanodet-plus-m_416.onnx" \
  "59d2f166088889c902f523bf08079391993491324f0d84847e3c4016a8f7cc3d"

echo "Models are in $DEST"
