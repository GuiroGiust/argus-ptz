#!/usr/bin/env bash
# One-line run: scripts/e2e/run.sh   (Linux box; fresh Xvfb + fresh XDG dirs each run)
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; ROOT="$(cd "$DIR/../.." && pwd)"
LOGDIR="${E2E_LOGDIR:-/tmp/argus-e2e-logs/$(date +%Y%m%d-%H%M%S)}"; mkdir -p "$LOGDIR"
TMPHOME="$(mktemp -d)"; export XDG_CONFIG_HOME="$TMPHOME/config" XDG_DATA_HOME="$TMPHOME/data" XDG_CACHE_HOME="$TMPHOME/cache"
export E2E_VISCA_LOG="$LOGDIR/visca.jsonl"
[ -x "$ROOT/src-tauri/target/debug/argus-ptz" ] || { echo "missing debug build: run scripts/e2e/build.sh"; exit 2; }
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; pkill -P $$ 2>/dev/null || true; rm -rf "$TMPHOME"; }
trap cleanup EXIT
node "$DIR/mock-visca.mjs" "${E2E_VISCA_PORT:-52381}" "$E2E_VISCA_LOG" > "$LOGDIR/mock-visca.log" 2>&1 & pids+=($!)
"$DIR/fake-camera.sh" 8090 > "$LOGDIR/fake-camera.log" 2>&1 & pids+=($!)
set +e
xvfb-run -a -s "-screen 0 1280x800x24" bash -c '
  tauri-driver > "'"$LOGDIR"'/tauri-driver.log" 2>&1 & D=$!
  for i in $(seq 1 50); do curl -sf http://127.0.0.1:4444/status >/dev/null && break; sleep 0.2; done
  node "'"$DIR"'/smoke.mjs"; rc=$?; kill $D 2>/dev/null; exit $rc' 2>&1 | tee "$LOGDIR/smoke.log"
rc=${PIPESTATUS[0]}
echo "exit=$rc log=$LOGDIR/smoke.log"; exit $rc
