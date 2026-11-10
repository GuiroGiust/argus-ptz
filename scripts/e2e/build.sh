#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

cd "$REPO_ROOT"
# box has no rustup default; tauri-cli runs rustc from the repo root
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
npx tauri build --debug --no-bundle --features e2e-mock-video --config scripts/e2e/tauri.e2e.conf.json
