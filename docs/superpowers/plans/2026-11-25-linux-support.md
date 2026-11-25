# Linux Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** LightBrowser builds and runs on Linux (CachyOS/KDE via XWayland) with WebKitGTK, while Windows stays unchanged.

**Architecture:** All engine/OS-specific code moves behind `src/platform/` (`windows.rs` = today's `wv2.rs`, `linux.rs` = WebKitGTK), with identical function names. Pure, portable helpers (local-page URLs, data dir, ad-block rule JSON, display-scale maths) live in small tested modules usable on both. CI on GitHub builds Linux and tests both platforms on every push.

**Tech Stack:** Rust 2024, eframe/egui 0.37 (winit), wry 0.57 (WebView2 / WebKitGTK), webkit2gtk 2.0.2 + webkit2gtk-sys 2.0.2, gtk 0.18, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-11-25-linux-support-design.md`

## Global Constraints

- Windows behaviour and code paths unchanged; existing tests (41) stay green on Windows.
- Linux: app runs as an X11 window (XWayland on Wayland); `GDK_BACKEND=x11` + winit X11; `gtk::init()` before any webview; GTK pumped so pages never freeze; idle CPU near zero when nothing changes.
- Built-in pages: `http://lb.localhost/…` (Windows) / `lb://localhost/…` (Linux). IPC origin check: Windows `host == "lb.localhost"`; Linux `scheme == "lb"` — never host `localhost`.
- Data dir: `%LOCALAPPDATA%\LightBrowser` (Windows); `$XDG_DATA_HOME/lightbrowser`, else `~/.local/share/lightbrowser` (Linux).
- Linux omits: Chrome extensions, picture-in-picture, tear-off windows, rounded page corners, title-bar tint.
- DRM: on Linux, a site asking for DRM triggers "This site needs protected video (DRM). [Open in default browser]"; tab menu "Open in default browser" on all platforms.
- Display: page bounds match the egui page rect in physical pixels at any scale (incl. fractional, multi-monitor); zoom badge shows the user's zoom only.
- Linux deps line: `sudo pacman -S --needed webkit2gtk-4.1 gtk3 gst-plugins-good gst-plugins-bad gst-libav`.
- No Linux machine here: Linux code is verified by CI (`ubuntu-latest`) and, if it works, a local `cargo check --target x86_64-unknown-linux-gnu`. The user tests on CachyOS.

## Review Focus

1. A website served from `http://localhost` (dev server) posting `set:`/`bm:`/`ext:` IPC on Linux — must be rejected (only `lb` scheme is ours).
2. Opening a second, third tab on Linux — must not fail (custom protocol and download handlers registered once per shared context); each download reported once.
3. Fractional scale (1.25/1.5) and moving the window to a monitor with another scale — page fills exactly its area, text not tiny/blurry, zoom badge unchanged.
4. Toggling the per-site ad-block shield on Linux — blocking turns off only for that site after reload, and back on.
5. Windows regression: every existing feature still works (extensions, PiP, tear-off, rounded corners) — CI Windows job + existing tests.

Tests pinning 1–4 are in Tasks 2–4 (pure helpers); 5 is the Windows CI job (Task 5).

---

### Task 1: Platform layer on Windows (pure refactor)

**Files:**
- Move: `src/wv2.rs` → `src/platform/windows.rs` (content unchanged except additions below)
- Create: `src/platform/mod.rs`
- Modify: `src/main.rs` (`mod platform;` replaces `mod wv2;`; `wv2::` → `platform::`; `#[cfg(windows)] mod extensions;` and gate its call sites), `Cargo.toml`

**Interfaces:**
- Produces (in `platform`, Windows now, Linux in Task 6, same names):
  - all current `wv2` functions and `pub type AdblockOff`
  - `pub struct Features { pub extensions: bool, pub pip: bool, pub tear_off: bool, pub drm: bool }` and `pub const FEATURES: Features` (Windows: all `true`; `drm` = engine plays DRM)
  - `pub fn init()` (Windows: no-op) — called first in `main()`
  - `pub fn pump()` (Windows: no-op) — called at the top of every `ui()`
  - `pub fn open_path(path: &std::path::Path, reveal: bool)` (Windows: today's `explorer` / `explorer /select,` calls)
  - `pub fn open_external(url: &str)` (Windows: `ShellExecuteW` "open" on the URL)
- `Cargo.toml`: move `windows` and `webview2-com` to `[target.'cfg(windows)'.dependencies]`.

- [ ] **Step 1:** Do the move/rename; replace every `std::process::Command::new("explorer")` in `main.rs` with `platform::open_path(..)`.
- [ ] **Step 2: Run** `.\build.ps1 test` — Expected: `41 passed`. **Run** `.\build.ps1 build` — Expected: `Finished`, no warnings.
- [ ] **Step 3: Commit** `Platform layer: move WebView2 code behind platform/`

---

### Task 2: Local page URLs and data dir (portable, TDD)

**Files:**
- Create: `src/local.rs`
- Modify: `src/main.rs` (URL constants, `is_internal`, `display_url`, IPC checks), `src/suggest.rs` (`is_web`), `src/store.rs` (`dir()`), `src/extensions.rs` (`dir()` uses `store::dir().join("extensions")`)

**Interfaces:**
- Produces:
  - macro `local!($path:literal)` (in `main.rs`, before the constants) → `concat!("http://lb.localhost", $path)` on Windows, `concat!("lb://localhost", $path)` otherwise; constants become `const HOME: &str = local!("/");` etc.
  - `pub const ORIGIN: &str = local!("")` exposed as `local::ORIGIN` (define the macro in `local.rs` with `#[macro_export]`-free `macro_rules!` + `pub(crate) use`).
  - `pub fn is_local(url: &str) -> bool` — `url.starts_with(ORIGIN)`
  - `pub fn is_local_request_for(windows: bool, scheme: Option<&str>, host: Option<&str>) -> bool` and `pub fn is_local_request(uri: &wry::http::Uri) -> bool` (calls the former with `cfg!(windows)`)
  - `store::data_dir_from(windows: bool, localappdata: Option<PathBuf>, xdg_data_home: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf`; `store::dir()` calls it with env values and creates the folder.

- [ ] **Step 1: Write failing tests** in `src/local.rs` and `src/store.rs`:

```rust
#[test] fn local_requests_by_platform() {   // Review Focus 1
    assert!(is_local_request_for(true, Some("http"), Some("lb.localhost")));
    assert!(!is_local_request_for(true, Some("http"), Some("localhost")));
    assert!(is_local_request_for(false, Some("lb"), Some("localhost")));
    assert!(!is_local_request_for(false, Some("http"), Some("localhost")));
    assert!(!is_local_request_for(false, Some("https"), Some("lb.localhost")));
}
#[test] fn local_urls() {
    assert!(is_local(&format!("{ORIGIN}/history")));
    assert!(!is_local("https://example.com/"));
}
// store.rs
#[test] fn data_dir_per_platform() {
    let p = |s: &str| Some(PathBuf::from(s));
    assert_eq!(data_dir_from(true, p("C:/U/AppData/Local"), None, None), PathBuf::from("C:/U/AppData/Local/LightBrowser"));
    assert_eq!(data_dir_from(false, None, p("/x/data"), p("/home/a")), PathBuf::from("/x/data/lightbrowser"));
    assert_eq!(data_dir_from(false, None, None, p("/home/a")), PathBuf::from("/home/a/.local/share/lightbrowser"));
}
```

- [ ] **Step 2: Run** `.\build.ps1 test` — Expected: compile errors (not defined).
- [ ] **Step 3: Implement** the Interfaces; replace every literal `"http://lb.localhost…"` and `host == "lb.localhost"` / `Some("lb.localhost")` in `main.rs` and `suggest.rs` with `local!`, `local::is_local`, `local::is_local_request(req.uri())`.
- [ ] **Step 4: Run** `.\build.ps1 test` — Expected: all pass (41 + 3). `grep -n "lb.localhost" src/*.rs` — Expected: only inside `local.rs` and tests.
- [ ] **Step 5: Commit** `Local page URLs and data dir per platform`

---

### Task 3: Ad-block rules as WebKit content-blocker JSON (portable, TDD)

**Files:** Modify `src/adblock.rs`

**Interfaces:**
- Produces: `pub fn content_blocker_json(off_sites: &[String]) -> String` — a JSON array: one `{"trigger":{"url-filter":F},"action":{"type":"block"}}` per `BLOCKED_HOSTS` entry with `F = "^https?://([^/]*\\.)?" + regex_escape(host) + "[:/]"`; one per `BLOCKED_PATHS` entry with `F = "^https?://([^/]*\\.)?" + regex_escape(host) + "(:[0-9]+)?" + regex_escape(path)`; then per off site `{"trigger":{"url-filter":".*","if-top-url":["^https?://([^/]*\\.)?"+regex_escape(site)+"[:/]"]},"action":{"type":"ignore-previous-rules"}}`. `fn regex_escape(s: &str) -> String` prefixes each of `. * + ? ( ) [ ] { } ^ $ | \` with a backslash.

- [ ] **Step 1: Write failing test** `content_blocker_rules`: parse with `serde_json`; assert array length == `BLOCKED_HOSTS.len() + BLOCKED_PATHS.len() + 1` for `off = ["example.com"]`; assert rule 0 url-filter == `"^https?://([^/]*\\.)?doubleclick\\.net[:/]"`; assert last rule action type == `"ignore-previous-rules"` with `if-top-url[0]` == `"^https?://([^/]*\\.)?example\\.com[:/]"` (Review Focus 4); with `off = []` length == hosts + paths.
- [ ] **Step 2: Run** `.\build.ps1 test` — Expected: compile error.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `.\build.ps1 test` — Expected: pass.
- [ ] **Step 5: Commit** `Ad-block: generate WebKit content-blocker rules`

---

### Task 4: Display-scale maths (portable, TDD)

**Files:** Create `src/scale.rs`; `mod scale;` in `main.rs`

**Interfaces:**
- Produces:
  - `pub fn physical_rect(x: f32, y: f32, w: f32, h: f32, ppp: f32) -> (i32, i32, u32, u32)` (round to nearest)
  - `pub fn engine_zoom(user_zoom: f64, ppp: f64) -> f64` = `user_zoom * ppp`
  - `pub fn user_zoom(engine_zoom: f64, ppp: f64) -> f64` = `engine_zoom / ppp` (ppp > 0)

- [ ] **Step 1: Write failing tests** (Review Focus 3):

```rust
#[test] fn physical_rect_fractional() {
    assert_eq!(physical_rect(8.0, 100.0, 1000.0, 600.0, 1.25), (10, 125, 1250, 750));
    assert_eq!(physical_rect(8.0, 100.0, 1000.0, 600.0, 1.0), (8, 100, 1000, 600));
}
#[test] fn zoom_round_trip() {
    assert!((engine_zoom(1.1, 1.25) - 1.375).abs() < 1e-9);
    assert!((user_zoom(engine_zoom(0.9, 1.5), 1.5) - 0.9).abs() < 1e-9);
}
```

- [ ] **Step 2: Run** `.\build.ps1 test` — Expected: compile error. **Step 3: Implement.** **Step 4: Run** — Expected: pass.
- [ ] **Step 5: Commit** `Display-scale maths for Linux page sizing`

---

### Task 5: Linux build check — CI and local check

**Files:** Create `.github/workflows/build.yml`

**Interfaces:** none (infrastructure).

- [ ] **Step 1: Write** the workflow: on `push` and `pull_request`; job `linux` (`ubuntu-latest`): `sudo apt-get update && sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libxdo-dev`, `cargo build --locked`, `cargo test --locked`; job `windows` (`windows-latest`): `cargo test --locked`. Cache `~/.cargo/registry` and `target` with `Swatinem/rust-cache@v2`.
- [ ] **Step 2: Local check (best effort):** `rustup target add x86_64-unknown-linux-gnu`, then `cargo check --target x86_64-unknown-linux-gnu` with the `-sys` crates' pkg-config probes bypassed (system-deps `SYSTEM_DEPS_<LIB>_NO_PKG_CONFIG=1` + empty `SYSTEM_DEPS_<LIB>_LIB` for each probed library). Expected: type-check errors only from our own code (Task 6 fixes them). If the -sys build scripts can't be bypassed, ledger a ruling and rely on CI.
- [ ] **Step 3: Commit** `CI: build on Linux, test on Linux and Windows`. (Pushing the branch so CI runs needs the user's OK — asked at handoff.)

---

### Task 6: Linux platform module and event loop

**Files:**
- Create: `src/platform/linux.rs`
- Modify: `src/platform/mod.rs`, `src/main.rs` (`main()` event-loop hook; `open_tab` protocol/download registration once; focus hand-back), `Cargo.toml` (`[target.'cfg(target_os = "linux")'.dependencies]`: `gtk = "0.18"`, `webkit2gtk = { version = "2.0", features = ["v2_40"] }`, `webkit2gtk-sys = "2.0"`, `glib = "0.18"`, `winit` at the version in `Cargo.lock`)

**Interfaces:**
- Consumes: Task 1 names; Task 3 `adblock::content_blocker_json`; Task 4 scale fns; Task 2 `store::dir()`.
- Produces: every `platform` function with the Task 1 signature, implemented per the spec's mapping table (§2): `install_blocker` (compile JSON with `webkit_user_content_filter_store_save` into `store::dir()/content-filters`, add with `webkit_user_content_manager_add_filter` to the tab's `UserContentManager`; `AdblockOff` changes → `pub fn refresh_blocker(wv: &WebView, off: &AdblockOff)` called by `main.rs::toggle_adblock` for each tab, Windows: no-op), `on_history`, `on_favicon` (enable favicon DB on the `WebContext`), `set_zoom`/`on_zoom` (via `scale::engine_zoom`/`user_zoom` with the current scale), find functions (active index counted locally), `on_audio`/`set_muted`, `on_fullscreen` (connect enter/leave, return `true` = handled by us), `on_focus` (`focus-in-event`), `print` (`PrintOperation::run_dialog`), `go_back`/`go_forward`, `downloads_dir` (`glib::user_special_dir(UserDirectory::Downloads)`), no-ops (`toggle_pip`, `round_corners`, `tint_title_bar`, `bring_to_front`), `maximized_overhang` → 0, `init()` (`std::env::set_var("GDK_BACKEND", "x11")` then `gtk::init()`), `pump()` (`while gtk::events_pending() { gtk::main_iteration_do(false); }`), `open_path` (`xdg-open <file>` or `<parent>` if `reveal`), `open_external` (`xdg-open <url>`), `FEATURES = { extensions: false, pip: false, tear_off: false, drm: false }`.
- Also: `pub fn page_bounds(rect: egui::Rect, ppp: f32) -> wry::Rect` — Windows: today's logical bounds; Linux: `scale::physical_rect` values passed as logical units (GTK scale forced to 1 via `GDK_SCALE=1` in `init()`). `pub fn set_scale(ppp: f32) -> bool` (Linux: stores ppp, returns true if changed; Windows: false). `main.rs` uses `page_bounds` everywhere it builds bounds; when `set_scale` returns true it re-applies each tab's zoom and forces re-layout.
- `main()`: on Linux set `NativeOptions::event_loop_builder` to call winit's `EventLoopBuilderExtX11::with_x11()`.
- Frame cadence on Linux: after `pump()`, `request_repaint_after(16 ms)` while any tab is loading or audible, else `request_repaint_after(250 ms)`.
- Custom protocol + download handlers: on Linux register on the first tab's builder only (keep per-tab on Windows); route download events by URL to the right toast (unchanged behaviour). (Review Focus 2.)

- `src/scripts/key.js`: capture the sender as `window.chrome?.webview` (WebView2) **or** `window.webkit?.messageHandlers?.ipc` (WebKitGTK — what wry's `window.ipc` uses on Linux), bound at injection; otherwise shortcuts and `pagedown` silently do nothing on Linux.

- [ ] **Step 1: Implement** the module and wiring.
- [ ] **Step 2: Run** `.\build.ps1 test` and `.\build.ps1 build` — Expected: Windows unchanged (pass / `Finished`, no warnings).
- [ ] **Step 3: Run** the Task 5 local Linux check (if available) — Expected: `Finished`. Otherwise CI after push.
- [ ] **Step 4: Commit** `Linux: WebKitGTK platform module and X11 event loop`

---

### Task 7: Feature gating in the UI

**Files:** Modify `src/main.rs`, `src/chrome.rs`, `src/start.html` (only if it links extensions)

**Interfaces:**
- Consumes: `platform::FEATURES`.
- Produces: `chrome::tab_strip(.., tear_off: bool)` — new last parameter; when false, dragging outside the strip never shows the ghost or emits the detach event.

- [ ] **Step 1:** Hide the puzzle button, pinned extension buttons, extensions menu/page commands and Web Store install handling when `!FEATURES.extensions`; skip `Action::Pip` and the PiP script when `!FEATURES.pip`; pass `FEATURES.tear_off` to `tab_strip`.
- [ ] **Step 2: Run** `.\build.ps1 test` / `.\build.ps1 build` — Expected: pass / `Finished`, no warnings (on Windows all features remain).
- [ ] **Step 3: Commit** `Hide features the platform can't support`

---

### Task 8: DRM → open in default browser

**Files:**
- Create: `src/scripts/drm.js`
- Modify: `src/main.rs` (`Action::Drm` from IPC `"drm"`, `Ev::Drm(u64)`, `Toast.open_url: Option<String>`, tab menu item)

**Interfaces:**
- Consumes: `platform::open_external`, `platform::FEATURES.drm`, the per-launch token (`__LB_TOKEN__`, as in `key.js`).
- `drm.js`: captures `window.chrome?.webview?.postMessage` / `window.webkit?.messageHandlers?.ipc?.postMessage` the same way `key.js` captures its sender (use whichever exists, bound at injection); wraps/defines `navigator.requestMediaKeySystemAccess` to post `k:<token>:drm` then return a rejected promise (`NotSupportedError`). Injected only when `!FEATURES.drm`.
- IPC handler: `shortcut_from_ipc` → `Action::Drm` ⇒ send `Ev::Drm(id)` (like `PageDown` → `Focus`).
- `Ev::Drm(id)`: if not already offered for that tab's current URL, show the toast "This site needs protected video (DRM)." with link "Open in default browser" → `open_external(url)`; remember offered URL per tab.
- Tab menu: "Open in default browser" (`tab:external:<id>`) on all platforms.

- [ ] **Step 1: Write failing test** in `main.rs` tests: `assert_eq!(Action::from_ipc("drm"), Some(Action::Drm));`
- [ ] **Step 2: Run** `.\build.ps1 test` — Expected: compile error. **Step 3: Implement.** **Step 4: Run** — Expected: pass; build `Finished`.
- [ ] **Step 5: Commit** `DRM sites: offer to open in the default browser`

---

### Task 9: Linux install scripts and README

**Files:** Create `install.sh`, `uninstall.sh`, `assets/lightbrowser.desktop`, `README.md`

- [ ] **Step 1:** `install.sh` (bash, `set -euo pipefail`): if `pkg-config --exists webkit2gtk-4.1` fails, print the Global Constraints `pacman` line and exit 1; `cargo build --release`; install binary to `~/.local/bin/lightbrowser`, desktop file to `~/.local/share/applications/lightbrowser.desktop` (`Exec=$HOME/.local/bin/lightbrowser`, `Icon=lightbrowser`, `Categories=Network;WebBrowser;`), icon `assets/icon-256.png` → `~/.local/share/icons/hicolor/256x256/apps/lightbrowser.png`; stop a running `~/.local/bin/lightbrowser` first. `uninstall.sh [--remove-data]` reverses it (data dir from Global Constraints). Mark both executable in git (`git update-index --chmod=+x`).
- [ ] **Step 2:** `README.md`: one-paragraph intro; "Windows" (`install.ps1`) and "Linux" (deps line, `./install.sh`, what's not available on Linux) sections.
- [ ] **Step 3:** CI Linux job runs `bash -n install.sh uninstall.sh` (syntax check). **Commit** `Linux install scripts and README`

---

### Task 10: Final verification

- [ ] **Step 1:** `.\build.ps1 test` — all pass; `.\build.ps1 build --release` — `Finished`.
- [ ] **Step 2:** With the user's OK, push `linux-support`; CI both jobs green.
- [ ] **Step 3:** Hand the user the CachyOS test checklist (install, open several tabs, video, fullscreen, find, zoom at their scale, shield toggle, DRM site → Firefox, downloads).
