#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

CLEAN=false
for arg in "$@"; do
  case "$arg" in
    --clean) CLEAN=true ;;
  esac
done

if [ "$CLEAN" = true ]; then
  echo "==> Cleaning previous build (inside container)..."
  docker run --rm --platform linux/amd64 -v "$PWD:/src" rust:1.97 \
    bash -lc 'rm -rf /src/target/aarch64-unknown-linux-gnu /src/spaph-arm64'
fi

echo "==> Building spaph for aarch64 (Debian Trixie container)..."
docker run --rm --platform linux/amd64 -v "$PWD:/src" rust:1.97 bash -lc '
set -e
export PATH="/usr/local/cargo/bin:$PATH"
export CARGO_TERM_COLOR=always
export BINDGEN_EXTRA_CLANG_ARGS="--target=aarch64-linux-gnu -I/usr/include/aarch64-linux-gnu -I/usr/include"
dpkg --add-architecture arm64
apt-get update >/dev/null
apt-get install -y --no-install-recommends \
  gcc-aarch64-linux-gnu libc6-dev:arm64 \
  libasound2-dev:arm64 libjack-jackd2-dev:arm64 \
  libxcb1-dev:arm64 libxcb-util-dev:arm64 \
  libpipewire-0.3-dev:arm64 clang pkg-config >/dev/null
rustup target add aarch64-unknown-linux-gnu >/dev/null
cd /src
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_PATH=/usr/lib/aarch64-linux-gnu/pkgconfig
cargo build --release --target aarch64-unknown-linux-gnu --features spaph-audio/pipewire
chown -R 1000:1000 /src/target/aarch64-unknown-linux-gnu 2>/dev/null || true
'

echo "==> Verifying binary..."
file target/aarch64-unknown-linux-gnu/release/spaph
MAX_GLIBC=$(aarch64-linux-gnu-strings target/aarch64-unknown-linux-gnu/release/spaph | grep -o 'GLIBC_[0-9.]*' | sort -V | tail -1)
echo "Max glibc requirement: $MAX_GLIBC"

cp target/aarch64-unknown-linux-gnu/release/spaph spaph-arm64
chown 1000:1000 spaph-arm64 2>/dev/null || true
echo "==> Done: spaph-arm64"
echo "Deploy with: scp spaph-arm64 root@<zynthian-ip>:/tmp/"