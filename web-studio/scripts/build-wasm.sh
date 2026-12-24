#!/usr/bin/env bash
# Builds hyperframes-wasm into src/engine/pkg (hyperframes_wasm.js, .d.ts and _bg.wasm).
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
crate="$here/../hyperframes-wasm"
out="$here/src/engine/pkg"
want="0.2.100"

have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)"
if [ "$have" != "$want" ]; then
  echo "wasm-bindgen $want is required (found: ${have:-none}): cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

if [ -n "${FAST:-}" ]; then export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16; fi
(cd "$crate" && cargo build --release --lib --target wasm32-unknown-unknown)
target="${CARGO_TARGET_DIR:-$crate/target}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
echo '{"type":"module"}' > "$tmp/package.json"
wasm-bindgen --target web --out-dir "$tmp/pkg" --out-name hyperframes_wasm \
  "$target/wasm32-unknown-unknown/release/hyperframes_wasm.wasm"
wasm="$tmp/pkg/hyperframes_wasm_bg.wasm"

# Old wasm-opt releases (108) break externref tables, so prefer the pinned binaryen and require its
# output to render the same bytes. FAST=1 skips LTO and wasm-opt for quick iteration.
PATH="$here/node_modules/.bin:$PATH"
if [ -z "${FAST:-}" ] && command -v wasm-opt >/dev/null && command -v node >/dev/null; then
  cp "$wasm" "$tmp/plain.wasm"
  before="$(node "$here/scripts/smoke-wasm.mjs" "$tmp/pkg")"
  # reference-types and multivalue are on by default in current rustc output.
  if wasm-opt -O3 --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
      --enable-mutable-globals --enable-reference-types --enable-multivalue "$tmp/plain.wasm" -o "$wasm" \
    && after="$(node "$here/scripts/smoke-wasm.mjs" "$tmp/pkg")" && [ "$before" = "$after" ]; then
    echo "wasm-opt: applied"
  else
    cp "$tmp/plain.wasm" "$wasm"
    echo "wasm-opt: skipped, its output failed the smoke render" >&2
  fi
else
  echo "wasm-opt: skipped (FAST, or wasm-opt/node not installed)"
fi

rm -rf "$out"
mkdir -p "$out"
cp "$tmp"/pkg/* "$out/"
raw="$(wc -c < "$out/hyperframes_wasm_bg.wasm")"
gz="$(gzip -9 -c "$out/hyperframes_wasm_bg.wasm" | wc -c)"
awk -v r="$raw" -v g="$gz" 'BEGIN { printf "hyperframes_wasm_bg.wasm: %.2f MiB raw, %.2f MiB gzip\n", r/1048576, g/1048576 }'
