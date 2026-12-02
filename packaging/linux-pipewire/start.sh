#!/usr/bin/env sh
# Portable launcher for the Linux native-PipeWire package.
# Use SPAPH_LOG_LEVEL / SPAPH_WEB_PORT / SPAPH_AUDIO_BACKEND to override the defaults below.
set -eu

cd "$(dirname "$0")"

exec ./spaph \
  --log-level "${SPAPH_LOG_LEVEL:-debug}" \
  --web \
  --web-port "${SPAPH_WEB_PORT:-8090}" \
  --audio-backend "${SPAPH_AUDIO_BACKEND:-pipewire}" \
  "$@"
