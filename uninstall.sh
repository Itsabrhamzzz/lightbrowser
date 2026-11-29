#!/usr/bin/env bash
# Removes the installed LightBrowser and its menu entry.
# Your browsing data (settings, bookmarks, cookies) is kept unless you pass --remove-data.
set -euo pipefail

bin="$HOME/.local/bin/lightbrowser"
data="${XDG_DATA_HOME:-$HOME/.local/share}/lightbrowser"

pkill -f "^$bin( |$)" 2>/dev/null || true
rm -f "$bin" \
    "$HOME/.local/share/applications/lightbrowser.desktop" \
    "$HOME/.local/share/icons/hicolor/256x256/apps/lightbrowser.png"

if [[ "${1:-}" == "--remove-data" ]]; then
    rm -rf "$data"
    echo "Removed LightBrowser and its data."
else
    echo "Removed LightBrowser. Your data is kept in $data (use --remove-data to delete it)."
fi
