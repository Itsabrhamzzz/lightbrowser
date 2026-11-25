# Linux support — design

Date: 2026-11-25 · Status: ready for approval (builder check done) · Branch: `linux-support`

## Intent

The user runs LightBrowser on two PCs — Windows and **CachyOS (Arch-based) with KDE Plasma** —
and wants it on both for daily use, possibly published publicly one day. The Linux build must be
solid enough for everyday browsing; Windows must keep working exactly as it does now.

## Goals

- `cargo build` works on Linux and the app runs on KDE Plasma (Wayland session) via **XWayland**.
- Everyday features work on Linux: tabs, split view, tear-off windows, address bar + suggestions,
  bookmarks (+ bar), history, downloads page, find in page, zoom, back/forward state, favicons,
  audio indicator + mute, video fullscreen, print, DevTools, ad blocking (incl. per-site toggle),
  start page and settings.
- Windows behaviour and code paths are unchanged.
- A free GitHub Actions job compile-checks the Linux build on every push, so compile errors are
  caught before the user tests.
- `install.sh` / `uninstall.sh` for Linux (per-user, no root), with a menu entry and icon.
- **DRM sites** (user decision): WebKitGTK can't play DRM video (Netflix, Disney+, Prime Video,
  Spotify web — the user needs these). LightBrowser offers to open such a page in the system's
  default browser (Firefox on CachyOS plays them), automatically when a site asks for DRM, and via
  an "Open in default browser" item in the tab menu (on every platform).
- Pages render correctly at **any display scale**, including fractional (125 %, 150 %) and several
  monitors with different scales (user doesn't know their setup). Target GPU: AMD/Intel (Mesa).

## Non-goals (this round)

- Native Wayland (needs a different window layer; see Approaches B/C — kept possible for later).
- Chrome extensions on Linux (WebKitGTK has no equivalent) — the puzzle button and extension pages
  are hidden on Linux.
- Picture-in-picture on Linux (WebKitGTK doesn't support it) — button/shortcut hidden.
- **Tear-off windows on Linux** (user decision): separate processes can't safely share WebKit
  storage, so on Linux dragging a tab out of the strip only reorders it; no new window. Can be
  built properly later (one process, several windows).
- Playing DRM video inside LightBrowser on Linux (Chromium/CEF engine considered and rejected for
  now: unsupported Widevine, large download, much more work).
- NVIDIA-specific renderer workarounds (user has AMD/Intel); can be added if needed.
- Rounded page corners and title-bar tinting on Linux (no equivalent for X11 child windows; pages
  are square-cornered on Linux).
- macOS. Packaging for distros/AUR (later, if publishing).

## Anti-goals

- Any regression on Windows.
- A Linux build that only "compiles": the shell must be usable daily (no frozen pages, no blank
  windows, no stuck focus).
- Two diverging copies of the app logic — platform differences live in one platform layer.

## Approaches considered (engine/window)

| | Approach | Trade-off |
|---|---|---|
| **A** | **Same egui shell + per-tab child webviews; WebKitGTK on Linux; app runs as an X11 window (XWayland on Wayland)** | **Chosen.** Smallest change, Windows untouched. Not native Wayland (text can be slightly soft with fractional scaling). |
| B | Native Wayland: GTK window hosting the egui UI on Linux | A second UI host just for Linux; much more code; platforms drift apart |
| C | Rewrite the toolbar/tabs as HTML in its own webview | Native everywhere, but rewrites the whole UI |

DRM follow-up (user picked the first): A + "open in default browser" · D: CEF (Chromium) on
Linux for DRM — unsupported Widevine, +150–200 MB, much more work · E: accept the gap.

## Key facts found (constraints)

- `wry` places a webview inside our window on Linux **only on X11** (`build_as_child`); it uses
  WebKitGTK (`webkit2gtk` 2.0 / `gtk` 0.18 in `Cargo.lock`), needs `gtk::init()` on the UI thread,
  and the GTK/GLib main context must be pumped regularly or pages freeze. Bounds must be set
  manually (already done everywhere).
- Built-in pages live at **`lb://localhost/…` on Linux** vs `http://lb.localhost/…` on Windows.
  Many places hard-code the Windows form (`HOME`, `EXT_PAGE`, `HISTORY_PAGE`, `DOWNLOADS_PAGE`,
  `MENU_PAGE`, `is_internal`, `display_url`, the IPC origin checks `host == "lb.localhost"`, the
  suggestion filter, history recording).
- `webkit2gtk` exposes the equivalents of our WebView2 calls (`can_go_back/forward`, `favicon`,
  `set_zoom_level`, `FindController`, `is_playing_audio`, `set_is_muted`, enter/leave-fullscreen
  signals, `PrintOperation`, GTK `focus-in-event`). Ad-block content filters are available only
  through `webkit2gtk-sys` (`webkit_user_content_filter_store_save`,
  `webkit_user_content_manager_add_filter`) — the safe binding skips `add_filter`.
- Windows-only today: `src/wv2.rs` (22 functions), `src/extensions.rs` (WebView2 profile
  extensions), `windows`/`webview2-com` deps, `explorer` process calls, `%LOCALAPPDATA%` data dir,
  `build.ps1`/`install.ps1`/`uninstall.ps1`. `build.rs` already guards its Windows-only part.

## Design

### 1. Platform layer

- Rename `src/wv2.rs` → `src/platform/windows.rs` (content unchanged) and add
  `src/platform/linux.rs` with **the same public function names and signatures**.
  `src/platform/mod.rs` re-exports the one for the target (`#[cfg(windows)]` / `#[cfg(target_os = "linux")]`).
  `main.rs` calls `platform::…` instead of `wv2::…`.
- Functions with no Linux equivalent are kept as no-ops on Linux (`round_corners`,
  `bring_to_front` → raise via GTK if needed, `tint_title_bar`, `maximized_overhang` → 0,
  `toggle_pip`) so `main.rs` needs few `cfg`s.
- New `platform::FEATURES` constants (e.g. `EXTENSIONS: bool`, `PIP: bool`) that the UI checks to
  hide the puzzle button, extension menu/pages, PiP shortcut.
- `Cargo.toml`: `windows` and `webview2-com` under `[target.'cfg(windows)'.dependencies]`;
  `gtk = "0.18"`, `webkit2gtk = "2.0"` (matching wry's versions), `webkit2gtk-sys`, `glib` under
  `[target.'cfg(target_os = "linux")'.dependencies]`. `extensions.rs` compiled on Windows only
  (`#[cfg(windows)] mod extensions;`), with the few call sites in `main.rs` gated.

### 2. Linux feature mapping (`platform/linux.rs`)

| Today (WebView2) | Linux (WebKitGTK via `WebViewExtUnix::webview()`) |
|---|---|
| `install_blocker` (request filter, per-site off) | Content-blocker JSON generated from `adblock::BLOCKED_HOSTS`/`BLOCKED_PATHS` (`url-filter` per host/path, `block` action) + one `ignore-previous-rules` rule with `if-top-url` for each site in `adblock_off`; compiled with `webkit_user_content_filter_store_save` into the data dir, added to each tab's `UserContentManager`. Rebuilt when the per-site list changes. `adblock::is_blocked` and its tests stay as the source of truth for the host list. |
| `on_history` | `notify::uri` + `load-changed` → `can_go_back()/can_go_forward()` |
| `on_favicon` | `notify::favicon` → cairo surface → PNG bytes (favicon database enabled on the shared `WebContext`) |
| `set_zoom` / `on_zoom` | `set_zoom_level` / `notify::zoom-level` |
| find (`on_find`, `find_start`, `find_step`, `find_stop`) | `FindController::search` (case-insensitive, wrap) / `count_matches` + `found-text`/`counted-matches` signals / `search_next`/`search_previous` / `search_finish`. Active index tracked locally (WebKit reports count, not index). |
| `on_audio` / `set_muted` | `notify::is-playing-audio`, `is_muted` / `set_is_muted` |
| `on_fullscreen` | `enter-fullscreen` / `leave-fullscreen` signals (return `false` to allow) |
| `on_focus` | GTK `focus-in-event` on the webview widget |
| `print` | `PrintOperation::new(webview).run_dialog(None)` |
| `go_back` / `go_forward` | `go_back()` / `go_forward()` |
| `downloads_dir` | `glib::user_special_dir(UserDirectory::Downloads)`, fallback `~/Downloads` |
| `toggle_pip`, `round_corners`, `tint_title_bar`, `maximized_overhang`, `bring_to_front` | no-ops / 0 |

### 3. Built-in page addresses

- One place defines the origin: `platform::LOCAL_ORIGIN` = `"http://lb.localhost"` (Windows) /
  `"lb://localhost"` (Linux). `HOME`, `EXT_PAGE`, `HISTORY_PAGE`, `DOWNLOADS_PAGE`, `MENU_PAGE`
  become functions or `format!`-built strings from it; `is_internal`, `display_url`, suggestion and
  history filters use a single `is_local(url)` helper.
- IPC origin checks use `is_local_request(uri)`: Windows `host == "lb.localhost"`; Linux
  `scheme == "lb"` (**not** host `localhost` — any website could be served from localhost).
- Built-in HTML pages already use relative URLs (`/api/...`, `/theme.css`), so they work on both.

### 4. Window & event loop on Linux

- Force winit's **X11** backend on Linux (via eframe `NativeOptions::event_loop_builder` with
  winit's `EventLoopBuilderExtX11::with_x11`), so it runs through XWayland on Wayland sessions.
- Call `gtk::init()` before creating any webview.
- Pump GTK every frame (`while gtk::events_pending() { gtk::main_iteration_do(false) }`) and keep
  frames coming at a modest rate while any tab is loading or playing audio (and a slow idle tick
  otherwise) so pages don't freeze; exact cadence is the builder's call, constrained by "no visible
  page freezes" and "idle CPU near zero when nothing changes".
- Custom borderless frame, drag, resize-from-edges, maximise and the tear-off ghost window keep
  using winit/egui viewport commands (they work on X11).

### 4b. Display scaling (from builder check)

- The egui window gets fractional scale from winit/X11 (`Xft.dpi`), but GTK3 under X11 scales by
  whole numbers only, and wry converts page bounds with GTK's scale factor. At fractional scales
  the page area and the egui layout would disagree.
- Required outcome: page bounds always match the egui page rect in physical pixels at any scale and
  on every monitor (moving the window between monitors included), with page text at the right size
  (not tiny, not blurry-doubled). Approach is the builder's call — e.g. set GDK scale to 1 and pass
  physical-pixel bounds, then apply the fractional factor as WebKit zoom combined with the user's
  own zoom level (the zoom badge must keep showing the user's zoom, not the combined value).
- Unit-test the pure conversion (logical rect + ppp → physical bounds; user zoom × scale → WebKit
  zoom and back).

### 4c. DRM sites → default browser

- An injected script (Linux only) wraps `navigator.requestMediaKeySystemAccess` (defining it if
  missing): it posts a token-protected `drm` message (same per-launch secret as `key.js`), then
  rejects as unsupported. The app shows the existing strip/toast: "This site needs protected video
  (DRM). [Open in default browser]" for that tab; once per tab per page load.
- Tab menu item "Open in default browser" on all platforms (`platform::open_external(url)`:
  `xdg-open` on Linux, the shell's default handler on Windows).

### 4d. Implementation notes from the builder check (must be handled)

- Register the `lb` custom protocol **once** per shared `WebContext` on Linux (wry rejects a second
  registration, so every tab after the first would fail); same care for the download handlers so
  each download is reported once.
- Force GTK onto X11 too (`GDK_BACKEND=x11` before `gtk::init()`), not only winit.
- `focus_parent` on Linux focuses wry's container, not our window — hand focus back to the egui
  window explicitly where `main.rs` relies on it (address bar, find bar, rename).
- On Linux the IPC request URI is the top-level page's, not the frame's — origin checks still use
  `is_local_request`, and the Chrome Web Store install path is Windows-only anyway.
- Let our own fullscreen logic drive fullscreen: handle WebKit's enter/leave-fullscreen so WebKit
  doesn't also try to fullscreen its widget.
- Codecs: install line adds GStreamer plugins for normal video/audio
  (`gst-plugins-good gst-plugins-bad gst-libav`).

### 5. Files, folders, processes

- Data dir: `%LOCALAPPDATA%\LightBrowser` (Windows, unchanged); `$XDG_DATA_HOME/lightbrowser`,
  else `~/.local/share/lightbrowser` (Linux). One function in `store.rs` (`base_data_dir`).
- "Open", "Show in folder", "Open Downloads folder": `explorer` on Windows; `xdg-open <file>` /
  `xdg-open <parent dir>` on Linux (one `platform::open_path(path, reveal: bool)`).
- Tear-off (`detach()`) is disabled on Linux (`platform::FEATURES.TEAR_OFF = false`): the drag
  outside the strip does nothing beyond reordering.

### 6. Build, install, CI

- `install.sh`: `cargo build --release`, copy to `~/.local/bin/lightbrowser`, install
  `~/.local/share/applications/lightbrowser.desktop` and the 256 px icon to
  `~/.local/share/icons/hicolor/256x256/apps/lightbrowser.png`; prints the one-line `pacman` command
  for dependencies if `webkit2gtk-4.1` is missing
  (`sudo pacman -S --needed webkit2gtk-4.1 gtk3 gst-plugins-good gst-plugins-bad gst-libav`).
  `uninstall.sh` removes those; keeps data unless `--remove-data`.
- `.github/workflows/build.yml`: on push, `ubuntu-latest` installs `libwebkit2gtk-4.1-dev
  libgtk-3-dev`, runs `cargo build` and `cargo test`; a `windows-latest` job runs `cargo test`
  too, guarding against Windows regressions.
- README section "Linux" with the dependency command and `./install.sh` (the README is new; keep it
  short).

## Testing

- Pure logic (adblock rules → content-blocker JSON, `is_local`/`is_local_request`, data dir
  selection) gets unit tests that run on both platforms in CI.
- The user builds and runs on CachyOS and reports issues; CI guarantees it compiles first.
- Windows: existing 41 tests + `cargo build` must stay green; quick manual smoke on Windows by the
  user is unchanged behaviour.

## Open decisions (builder's calls; user can override)

1. GTK pumping cadence (see §4).
2. On Linux the settings toggle "Reopen tabs on start" etc. are unchanged; the start page hides
   nothing except extension links.
3. Find-in-page "active match index" on Linux is tracked by counting next/previous steps (WebKit
   doesn't report it).

## Left to the builder

- Internal structure of `platform/linux.rs`, signal-handler plumbing, error handling for the
  content-filter store, CI caching.
