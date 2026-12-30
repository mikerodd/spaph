#!/usr/bin/env sh
# Portable launcher for the Linux native-PipeWire package.
# Use SPAPH_LOG_LEVEL / SPAPH_WEB_PORT / SPAPH_AUDIO_BACKEND to override the defaults below.
set -eu

cd "$(dirname "$0")"

# Supervise spaph: a web restart ends it with exit code 75, and only that
# code relaunches it. `quit` (0) and crashes propagate unchanged.
export SPAPH_SUPERVISED=1
code=0
while true; do
  code=0
  ./spaph \
    --log-level "${SPAPH_LOG_LEVEL:-info}" \
    --web \
    --web-port "${SPAPH_WEB_PORT:-8090}" \
    --audio-backend "${SPAPH_AUDIO_BACKEND:-pipewire}" \
    "$@" || code=$?
  if [ "$code" -ne 75 ]; then
    break
  fi
done
exit "$code"
