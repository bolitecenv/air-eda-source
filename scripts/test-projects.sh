#!/usr/bin/env bash
# Integration check run entirely from the public tree.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
unset AIR_EDA_BACKEND_SOURCE AIR_EDA_WASM_PREBUILT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/backend/target}"
(cd "$root/backend" && cargo build --locked -p api-rs)
cd "$root/frontend/web"
npm ci --no-audit --no-fund
npm run build
samples="$root/docs/samples"
node scripts/check-oss-projects.mjs "$CARGO_TARGET_DIR/debug/api-rs" "$samples/rc-low-pass.air-eda.zip" \
  "$samples/metal-detector/air.air-eda.zip" "$samples/metal-detector/ring-5mm.air-eda.zip"
