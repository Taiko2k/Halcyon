#!/usr/bin/env bash
# Puts Halcyon's launcher in the desktop's app menu. The launcher has a button for this too.
set -euo pipefail
root="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
target="${HALCYON_TARGET_DIR:-target/host}"
[[ "$target" = /* ]] || target="$root/$target"
bin="$target/release/halcyon-launcher"
if [ ! -x "$bin" ]; then
  echo "The launcher is not built; run tools/build-host.sh first." >&2
  exit 1
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$data/applications"
install -Dm644 "$root/data/icons/hicolor/scalable/apps/halcyon-vr.svg" "$data/icons/hicolor/scalable/apps/halcyon-vr.svg"
cat > "$data/applications/org.halcyon.Launcher.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Halcyon
Comment=Start and set up Halcyon, the VR dashboard
Exec="$bin"
Icon=halcyon-vr
Categories=Utility;
StartupNotify=true
ENTRY
update-desktop-database "$data/applications" 2>/dev/null || true
echo "Installed $data/applications/org.halcyon.Launcher.desktop"
