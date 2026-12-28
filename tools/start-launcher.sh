#!/usr/bin/env bash
# Starts Halcyon's launcher, or shows its window if it runs already: from there Halcyon is started,
# connected with the desktop, Envision and SteamVR, and its jobs can be seen. Also puts it in the
# app menu. Halcyon itself starts with tools/halcyon-host-run.sh.
set -euo pipefail
root="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
bin="$root/target/host/release/halcyon-launcher"
if [ ! -x "$bin" ]; then
  echo "The launcher is not built; run tools/build-host.sh first." >&2
  exit 1
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$data/applications/org.halcyon.Launcher.desktop"
new="[Desktop Entry]
Type=Application
Name=Halcyon
Comment=Start and set up Halcyon, the VR dashboard
Exec=\"$bin\"
Icon=halcyon-vr
Categories=Utility;
StartupNotify=true"
if [ "$(cat "$entry" 2>/dev/null)" != "$new" ]; then
  mkdir -p "$data/applications"
  install -Dm644 "$root/data/icons/hicolor/scalable/apps/halcyon-vr.svg" "$data/icons/hicolor/scalable/apps/halcyon-vr.svg"
  printf '%s\n' "$new" > "$entry"
  update-desktop-database "$data/applications" 2>/dev/null || true
fi
exec "$bin" "$@"
