# LightBrowser

A light, fast web browser written in Rust: an egui toolbar and tab strip around the system's own
web engine (WebView2 on Windows, WebKitGTK on Linux). Tabs, split view, bookmarks, history,
downloads, find in page, zoom, per-site ad blocking and session restore.

## Windows

Needs the Rust toolchain and the Visual Studio C++ build tools. From PowerShell:

```powershell
.\install.ps1          # build, install to %LOCALAPPDATA%\Programs\LightBrowser, add shortcuts
.\uninstall.ps1        # remove it (add -RemoveData to delete your browsing data too)
```

## Linux

Needs the Rust toolchain plus WebKitGTK, GTK 3 and the GStreamer codecs. On Arch / CachyOS:

```sh
sudo pacman -S --needed webkit2gtk-4.1 gtk3 gst-plugins-good gst-plugins-bad gst-libav
./install.sh           # build, install to ~/.local/bin, add to the app menu
./uninstall.sh         # remove it (add --remove-data to delete your browsing data too)
```

On Arch-based distros you can install it as a pacman package instead (dependencies are pulled
in automatically; remove it with `pacman -R lightbrowser-git`):

```sh
cd packaging/arch && makepkg -si
```

(On Debian / Ubuntu the build packages are `libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev`.)

LightBrowser runs as an X11 window, so on Wayland desktops it uses XWayland. Data lives in
`~/.local/share/lightbrowser`.

Not available on Linux: Chrome extensions, picture-in-picture, dragging a tab out into its own
window, and DRM-protected video (Netflix, Spotify…) — for those sites LightBrowser offers to open
the page in your default browser.
