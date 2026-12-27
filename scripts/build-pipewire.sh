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

CARGO="cargo"
if command -v cargo +1.97.1 >/dev/null 2>&1; then CARGO="cargo +1.97.1"; fi

if [ "$CLEAN" = true ]; then
  echo "==> Cleaning previous build..."
  $CARGO clean
  rm -rf dist/spaph-linux-x86_64-pipewire dist/spaph-linux-x86_64-pipewire-debug
fi

PROFILE=debug
RELEASE_FLAG=""
PACKAGE=spaph-linux-x86_64-pipewire-debug
if [ "$RELEASE" = true ]; then
  PROFILE=release
  RELEASE_FLAG="--release"
  PACKAGE=spaph-linux-x86_64-pipewire
fi

echo "==> Building spaph (native PipeWire)..."
$CARGO build $RELEASE_FLAG --features web,spaph-audio/pipewire

OUT="dist/$PACKAGE"
rm -rf "$OUT"
mkdir -p "$OUT/config" "$OUT/scripts"
cp "target/$PROFILE/spaph" "$OUT/"
cp -R crates/spaph-web/assets "$OUT/web"
cp -R crates/spaph-web/examples/gig "$OUT/scenes"
cp config/spaph.linux.json "$OUT/config/spaph.json"
if [ "$RELEASE" != true ]; then
  # Debug package: backing_dir is relative to the config dir (dist/<pkg>/config),
  # one level deeper than the repo config location (config/).
  sed -i 's#\.\./persodoc/playalong#../../../persodoc/playalong#' "$OUT/config/spaph.json"
fi
cp packaging/linux-pipewire/start.sh "$OUT/start.sh"
chmod +x "$OUT/start.sh"

if [ "$RELEASE" = true ]; then
  tar -C dist -czf "dist/$PACKAGE.tar.gz" "$PACKAGE"
  echo "==> Done: dist/$PACKAGE.tar.gz"
else
  echo "==> Done: $OUT"
fi
