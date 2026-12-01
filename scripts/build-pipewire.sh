#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

CLEAN=false
RELEASE=false
for arg in "$@"; do
  case "$arg" in
    --clean) CLEAN=true ;;
    --release) RELEASE=true ;;
  esac
done

# Native PipeWire backend needs libpipewire headers; bindgen (used by
# libspa-sys) needs the multiarch glibc include path on recent clang.
export PATH="/home/michel/.cargo/bin:$PATH"
export BINDGEN_EXTRA_CLANG_ARGS="-I/usr/include/x86_64-linux-gnu"
export LIBRARY_PATH="${LIBRARY_PATH:-/tmp/opencode/lv2-dev/usr/lib/x86_64-linux-gnu}"
export PKG_CONFIG_PATH="${PKG_CONFIG_PATH:-/tmp/opencode/lv2-dev/usr/lib/x86_64-linux-gnu/pkgconfig}"

CARGO="cargo"
if command -v cargo +1.97.1 >/dev/null 2>&1; then CARGO="cargo +1.97.1"; fi

if [ "$CLEAN" = true ]; then
  echo "==> Cleaning previous build..."
  $CARGO clean
fi

PROFILE=debug
RELEASE_FLAG=""
if [ "$RELEASE" = true ]; then
  PROFILE=release
  RELEASE_FLAG="--release"
fi

echo "==> Building spaph (native PipeWire + LV2)..."
$CARGO build $RELEASE_FLAG --features spaph-audio/pipewire,lv2

echo "==> Done: target/$PROFILE/spaph"