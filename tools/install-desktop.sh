#!/bin/sh
# Install the menu entry and icon for the current user (KDE/GNOME launchers, taskbar).
# Run it from the unpacked release download, or from the repo after `cargo build --release`.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
if [ -x "$REPO/filament-manager" ]; then
  BIN="$REPO/filament-manager"            # release download
else
  BIN="$REPO/target/release/filament-manager"
fi
[ -x "$BIN" ] || { echo "build first: cargo build --release" >&2; exit 1; }

install -Dm644 "$REPO/assets/filament-manager.svg" "$DATA/icons/hicolor/scalable/apps/filament-manager.svg"
for s in 32 48 64 128 256; do
  install -Dm644 "$REPO/assets/icon-$s.png" "$DATA/icons/hicolor/${s}x${s}/apps/filament-manager.png"
done

install -d "$DATA/applications"
cat > "$DATA/applications/filament-manager.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Filament Manager
GenericName=3D printer filament manager
Comment=Creality Print presets, CFS slots and the K2 filament list in one place
Exec=$BIN
Icon=filament-manager
Terminal=false
Categories=Utility;Engineering;
StartupWMClass=filament-manager
DESKTOP

command -v update-desktop-database >/dev/null && update-desktop-database "$DATA/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$DATA/icons/hicolor" || true
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "Installed: $DATA/applications/filament-manager.desktop"
