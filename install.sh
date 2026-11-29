#!/usr/bin/env bash
# Builds LightBrowser (release) and installs it for the current user - no root needed.
# Adds it to the app menu. Run again to update.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin="$HOME/.local/bin/lightbrowser"
desktop="$HOME/.local/share/applications/lightbrowser.desktop"
icon="$HOME/.local/share/icons/hicolor/256x256/apps/lightbrowser.png"

if ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
    echo "LightBrowser needs WebKitGTK, GTK 3 and the GStreamer codecs. Install them with:" >&2
    echo "  sudo pacman -S --needed webkit2gtk-4.1 gtk3 gst-plugins-good gst-plugins-bad gst-libav" >&2
    exit 1
fi

(cd "$root" && cargo build --release)

# Close a running installed copy so the binary can be replaced.
if pkill -f "^$bin( |$)" 2>/dev/null; then
    for _ in $(seq 1 30); do
        pgrep -f "^$bin( |$)" >/dev/null || break
        sleep 0.5
    done
fi

install -Dm755 "$root/target/release/lightbrowser" "$bin"
install -Dm644 "$root/assets/icon-256.png" "$icon"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<EOF
[Desktop Entry]
Type=Application
Name=LightBrowser
Comment=A light web browser
Exec=$bin
Icon=lightbrowser
Terminal=false
Categories=Network;WebBrowser;
EOF
command -v update-desktop-database >/dev/null && update-desktop-database -q "$(dirname "$desktop")" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" || true

echo "Installed to $bin"
echo "LightBrowser is in your app menu."
