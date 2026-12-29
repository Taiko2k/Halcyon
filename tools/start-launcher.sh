#!/usr/bin/env bash
# Starts Halcyon's launcher, or shows its window if it runs already: from there VR and Halcyon are
# started, Halcyon is connected with the desktop, Envision and SteamVR, and its jobs can be seen. Halcyon itself starts
# with tools/halcyon-host-run.sh.
set -euo pipefail
root="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
bin="$root/target/host/release/halcyon-launcher"
if [ ! -x "$bin" ]; then
  echo "The launcher is not built; run tools/build-host.sh first." >&2
  exit 1
fi
exec "$bin" "$@"
