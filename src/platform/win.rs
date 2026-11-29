//! Windows: direct WebView2 calls that wry doesn't wrap (request blocking, PiP via DevTools, history
//! state, favicons, zoom, find-in-page…), plus Windows shell helpers.

use std::path::{Path, PathBuf};

use super::{AdblockOff, Features};

pub const FEATURES: Features = Features { extensions: true, pip: true, tear_off: true, drm: true };

/// Called first thing in `main` (nothing to set up on Windows).
pub fn init() {}

/// Called every frame (WebView2 runs on our own message loop; nothing to pump).
pub fn pump(_ctx: &eframe::egui::Context) {}

/// Open a file with its default app, or show it selected in Explorer (`reveal`).
pub fn open_path(path: &Path, reveal: bool) {
    let mut cmd = std::process::Command::new("explorer");
    if reveal {
        cmd.arg(format!("/select,{}", path.display()));
    } else {
        cmd.arg(path);
    }
    let _ = cmd.spawn();
}

/// Open a web address in the system's default browser.
pub fn open_external(url: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
    }
}

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use wry::{WebView, WebViewExtWindows};

use crate::adblock;

/// The request filter reads `off` live, so a changed list only needs `then_run` (e.g. a reload).
pub fn refresh_blocker(wv: &WebView, _off: &AdblockOff, then_run: Option<&'static str>) {
    if let Some(js) = then_run {
        let _ = wv.evaluate_script(js);
    }
}

/// A page rectangle (egui points) as webview bounds; WebView2 scales logical units itself.
pub fn page_bounds(rect: eframe::egui::Rect, _ppp: f32) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(rect.left() as f64, rect.top() as f64).into(),
        size: wry::dpi::LogicalSize::new(rect.width() as f64, rect.height() as f64).into(),
    }
}

/// The request filter is in place as soon as the tab exists.
pub fn load_after_blocker(wv: &WebView, url: &str) {
    let _ = wv.load_url(url);
}

/// WebView2 follows the display scale itself.
pub fn set_scale(_ppp: f32) -> bool {
    false
}

/// `focus_parent` already gives our window the keyboard focus on Windows.
pub fn focus_window(_id: Option<isize>) {}

/// Toolbar/shortcut entry point into the injected PiP helper (scripts/pip.js).
const PIP_JS: &str = "(async () => window.__lbTogglePip ? await window.__lbTogglePip() : 'unavailable')()";

/// Drop ad/tracker requests at the network layer, unless the page's own site (`page_host`, kept
/// up to date by the caller) is in `off`.
pub fn install_blocker(wv: &WebView, page_host: std::sync::Arc<std::sync::Mutex<String>>, off: AdblockOff) {
    let core = wv.webview();
    let env = wv.environment();
    unsafe {
        let _ = core.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut uri = PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            let allowed = {
                let host = page_host.lock().map(|h| h.clone()).unwrap_or_default();
                !host.is_empty() && off.read().is_ok_and(|s| s.contains(&host))
            };
            if !allowed && adblock::is_blocked(&take_pwstr(uri)) {
                let resp = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::from(""))?;
                args.SetResponse(&resp)?;
            }
            Ok(())
        }));
        let _ = core.add_WebResourceRequested(&handler, &mut 0);
    }
}

/// Toggle picture-in-picture. Runs through the DevTools protocol with `userGesture: true`,
/// because browsers only allow PiP requests that follow a user action.
pub fn toggle_pip(wv: &WebView) {
    let params = serde_json::json!({ "expression": PIP_JS, "awaitPromise": true, "userGesture": true }).to_string();
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    unsafe {
        let _ = wv
            .webview()
            .CallDevToolsProtocolMethod(&HSTRING::from("Runtime.evaluate"), &HSTRING::from(params), &handler);
    }
}

/// Open the browser's print dialog for the page.
pub fn print(wv: &WebView) {
    if let Ok(c) = wv.webview().cast::<ICoreWebView2_16>() {
        unsafe {
            let _ = c.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER);
        }
    }
}

pub fn go_back(wv: &WebView) {
    unsafe {
        let _ = wv.webview().GoBack();
    }
}

pub fn go_forward(wv: &WebView) {
    unsafe {
        let _ = wv.webview().GoForward();
    }
}

/// Report (can_go_back, can_go_forward) whenever the tab's history changes.
pub fn on_history(wv: &WebView, notify: impl Fn(bool, bool) + 'static) {
    let core = wv.webview();
    let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(c) = sender {
            let (mut b, mut f) = (BOOL(0), BOOL(0));
            unsafe {
                let _ = c.CanGoBack(&mut b);
                let _ = c.CanGoForward(&mut f);
            }
            notify(b.as_bool(), f.as_bool());
        }
        Ok(())
    }));
    unsafe {
        let _ = core.add_HistoryChanged(&handler, &mut 0);
    }
}

/// Report when this tab's page gets keyboard focus (a click anywhere in it, iframes included).
pub fn on_focus(wv: &WebView, notify: impl Fn() + 'static) {
    let controller = wv.controller();
    let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
        notify();
        Ok(())
    }));
    unsafe {
        let _ = controller.add_GotFocus(&handler, &mut 0);
    }
}

/// Report whether the page shows a fullscreen element (video fullscreen etc.). Comes from WebView2
/// itself, so a page can't fake it with a message.
pub fn on_fullscreen(wv: &WebView, notify: impl Fn(bool) + 'static) {
    let core = wv.webview();
    let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(c) = sender {
            let mut full = BOOL(0);
            unsafe {
                let _ = c.ContainsFullScreenElement(&mut full);
            }
            notify(full.as_bool());
        }
        Ok(())
    }));
    unsafe {
        let _ = core.add_ContainsFullScreenElementChanged(&handler, &mut 0);
    }
}

/// Report (playing audio, muted) whenever either changes.
pub fn on_audio(wv: &WebView, notify: impl Fn(bool, bool) + Clone + 'static) {
    let Ok(core) = wv.webview().cast::<ICoreWebView2_8>() else { return };
    let report = |sender: Option<ICoreWebView2>, n: &dyn Fn(bool, bool)| {
        if let Some(c) = sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok()) {
            let (mut playing, mut muted) = (BOOL(0), BOOL(0));
            unsafe {
                let _ = c.IsDocumentPlayingAudio(&mut playing);
                let _ = c.IsMuted(&mut muted);
            }
            n(playing.as_bool(), muted.as_bool());
        }
    };
    let (n1, n2) = (notify.clone(), notify);
    let h1 = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |s, _| {
        report(s, &n1);
        Ok(())
    }));
    let h2 = IsMutedChangedEventHandler::create(Box::new(move |s, _| {
        report(s, &n2);
        Ok(())
    }));
    unsafe {
        let _ = core.add_IsDocumentPlayingAudioChanged(&h1, &mut 0);
        let _ = core.add_IsMutedChanged(&h2, &mut 0);
    }
}

pub fn set_muted(wv: &WebView, muted: bool) {
    if let Ok(c) = wv.webview().cast::<ICoreWebView2_8>() {
        unsafe {
            let _ = c.SetIsMuted(muted);
        }
    }
}

/// Report the page's favicon as PNG bytes (empty when the page has none).
pub fn on_favicon(wv: &WebView, notify: impl Fn(Vec<u8>) + Clone + 'static) {
    let Ok(core) = wv.webview().cast::<ICoreWebView2_15>() else { return };
    let handler = FaviconChangedEventHandler::create(Box::new(move |sender, _| {
        let Some(c) = sender.and_then(|s| s.cast::<ICoreWebView2_15>().ok()) else { return Ok(()) };
        let n = notify.clone();
        let done = GetFaviconCompletedHandler::create(Box::new(move |_, stream| {
            n(stream.map(|s| read_stream(&s)).unwrap_or_default());
            Ok(())
        }));
        unsafe {
            let _ = c.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done);
        }
        Ok(())
    }));
    unsafe {
        let _ = core.add_FaviconChanged(&handler, &mut 0);
    }
}

fn read_stream(s: &windows::Win32::System::Com::IStream) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let mut read = 0u32;
        let hr = unsafe { s.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) };
        if hr.is_err() || read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    out
}

pub fn set_zoom(wv: &WebView, factor: f64) {
    unsafe {
        let _ = wv.controller().SetZoomFactor(factor);
    }
}

/// Report the zoom factor whenever it changes (our buttons or the page's Ctrl+wheel / Ctrl+±).
pub fn on_zoom(wv: &WebView, notify: impl Fn(f64) + 'static) {
    let controller = wv.controller();
    let handler = ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(c) = sender {
            let mut z = 1.0;
            unsafe {
                let _ = c.ZoomFactor(&mut z);
            }
            notify(z);
        }
        Ok(())
    }));
    unsafe {
        let _ = controller.add_ZoomFactorChanged(&handler, &mut 0);
    }
}

fn finder(wv: &WebView) -> Option<ICoreWebView2Find> {
    unsafe { wv.webview().cast::<ICoreWebView2_28>().ok()?.Find().ok() }
}

/// Report (active match index, match count) while a find session runs.
pub fn on_find(wv: &WebView, notify: impl Fn(i32, i32) + Clone + 'static) {
    let Some(find) = finder(wv) else { return };
    let report = move |f: Option<ICoreWebView2Find>, n: &dyn Fn(i32, i32)| {
        if let Some(f) = f {
            let (mut i, mut c) = (0, 0);
            unsafe {
                let _ = f.ActiveMatchIndex(&mut i);
                let _ = f.MatchCount(&mut c);
            }
            n(i, c);
        }
    };
    let (n1, n2) = (notify.clone(), notify);
    let h1 = FindMatchCountChangedEventHandler::create(Box::new(move |f, _| {
        report(f, &n1);
        Ok(())
    }));
    let h2 = FindActiveMatchIndexChangedEventHandler::create(Box::new(move |f, _| {
        report(f, &n2);
        Ok(())
    }));
    unsafe {
        let _ = find.add_MatchCountChanged(&h1, &mut 0);
        let _ = find.add_ActiveMatchIndexChanged(&h2, &mut 0);
    }
}

/// Start (or restart) a find for `term`, highlighting every match. Returns false if this WebView2
/// runtime has no find API.
pub fn find_start(wv: &WebView, term: &str) -> bool {
    let Some(find) = finder(wv) else { return false };
    let Ok(env) = wv.environment().cast::<ICoreWebView2Environment15>() else { return false };
    unsafe {
        let Ok(opts) = env.CreateFindOptions() else { return false };
        let _ = opts.SetFindTerm(&HSTRING::from(term));
        let _ = opts.SetShouldHighlightAllMatches(true);
        let _ = opts.SetSuppressDefaultFindDialog(true);
        let done = FindStartCompletedHandler::create(Box::new(|_| Ok(())));
        find.Start(&opts, &done).is_ok()
    }
}

pub fn find_step(wv: &WebView, forward: bool) {
    if let Some(f) = finder(wv) {
        unsafe {
            let _ = if forward { f.FindNext() } else { f.FindPrevious() };
        }
    }
}

pub fn find_stop(wv: &WebView) {
    if let Some(f) = finder(wv) {
        unsafe {
            let _ = f.Stop();
        }
    }
}

/// The user's Downloads folder (falls back to %USERPROFILE%\Downloads).
pub fn downloads_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let path = PathBuf::from(p.to_string().unwrap_or_default());
            CoTaskMemFree(Some(p.0 as _));
            if !path.as_os_str().is_empty() {
                return path;
            }
        }
    }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads")
}

/// Clip the page to a rounded rectangle (`w`/`h`/`radius` in physical pixels). Applied to wry's
/// container window, which clips the WebView2 windows inside it.
pub fn round_corners(wv: &WebView, w: i32, h: i32, radius: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    let mut hwnd = HWND::default();
    unsafe {
        if wv.controller().ParentWindow(&mut hwnd).is_err() || hwnd.is_invalid() {
            return;
        }
        let region = if radius > 0 { Some(CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2)) } else { None };
        // On success the system owns the region.
        SetWindowRgn(hwnd, region, true);
    }
}

/// Raise wry's container window above its siblings (used for the dropdown panel).
pub fn bring_to_front(wv: &WebView) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    let mut hwnd = HWND::default();
    unsafe {
        if wv.controller().ParentWindow(&mut hwnd).is_ok() && !hwnd.is_invalid() {
            let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// Colour Windows' title bar to match the toolbar (Windows 11; ignored elsewhere).
pub fn tint_title_bar(window: &impl wry::raw_window_handle::HasWindowHandle, bg: [u8; 3], text: [u8; 3], dark: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    use wry::raw_window_handle::RawWindowHandle;
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    let hwnd = HWND(h.hwnd.get() as *mut _);
    let colorref = |c: [u8; 3]| u32::from(c[0]) | u32::from(c[1]) << 8 | u32::from(c[2]) << 16;
    let set = |attr, value: u32| unsafe {
        let _ = DwmSetWindowAttribute(hwnd, attr, &value as *const u32 as _, 4);
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    set(DWMWA_CAPTION_COLOR, colorref(bg));
    set(DWMWA_BORDER_COLOR, colorref(bg));
    set(DWMWA_TEXT_COLOR, colorref(text));
    // Borderless windows lose the rounded corners; ask for them back (Windows 11).
    set(windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE, 2 /* DWMWCP_ROUND */);
}

/// How far (in physical pixels) a maximized borderless window hangs past the screen edges: Windows
/// keeps the invisible resize frame outside the work area, so content there would be cut off.
pub fn maximized_overhang(dpi: u32) -> i32 {
    use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows::Win32::UI::WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CYSIZEFRAME};
    unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) }
}

/// The native handle of our main window (for child overlays like the split preview).
pub fn window_id(window: &impl wry::raw_window_handle::HasWindowHandle) -> Option<isize> {
    use wry::raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

thread_local! {
    static SPLIT_PREVIEW: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Mouse clicks fall through the preview bar to whatever is under it.
unsafe extern "system" fn preview_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, HTTRANSPARENT, WM_NCHITTEST};
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Show the split-view divider preview at `rect` (x, y, w, h in physical pixels of the main
/// window's client area), or hide it with `None`. It's a tiny borderless popup owned by the main
/// window: WebView2 paints over sibling child windows regardless of z-order, but an owned popup is
/// always composited above its owner. It never activates and the mouse passes through it.
pub fn split_preview(parent: isize, rect: Option<[i32; 4]>, color: [u8; 3]) {
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, HWND, POINT};
    use windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, InvalidateRect, SetWindowRgn};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    let mut hwnd = HWND(SPLIT_PREVIEW.with(|c| c.get()) as *mut _);
    unsafe {
        let Some([cx, cy, w, h]) = rect else {
            if !hwnd.is_invalid() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            return;
        };
        // Client coordinates -> screen coordinates (the popup lives in screen space).
        let mut origin = POINT { x: cx, y: cy };
        let _ = ClientToScreen(HWND(parent as *mut _), &mut origin);
        let (x, y) = (origin.x, origin.y);
        let brush = CreateSolidBrush(COLORREF(u32::from(color[0]) | u32::from(color[1]) << 8 | u32::from(color[2]) << 16));
        if hwnd.is_invalid() {
            let Ok(module) = GetModuleHandleW(None) else { return };
            let class = WNDCLASSW {
                lpfnWndProc: Some(preview_proc),
                hInstance: module.into(),
                lpszClassName: w!("LightBrowserSplitPreview"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let Ok(created) = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                w!("LightBrowserSplitPreview"),
                None,
                WS_POPUP,
                x,
                y,
                w,
                h,
                Some(HWND(parent as *mut _)),
                None,
                Some(module.into()),
                None,
            ) else {
                return;
            };
            hwnd = created;
            // Layered + transparent makes the popup click-through; keep it fully opaque.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SPLIT_PREVIEW.with(|c| c.set(hwnd.0 as isize));
        }
        // Swap in the current accent colour (the old brush is ours to free).
        let old = SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush.0 as isize);
        if old != 0 {
            let _ = DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(old as *mut _));
        }
        let r = (w.min(h) / 2).max(1);
        SetWindowRgn(hwnd, Some(CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2)), false);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Hidden tabs ask WebView2 to keep their memory low; shown tabs go back to normal.
pub fn set_background(wv: &WebView, background: bool) {
    let level = if background { wry::MemoryUsageLevel::Low } else { wry::MemoryUsageLevel::Normal };
    let _ = wv.set_memory_usage_level(level);
}

/// Suspend a hidden tab's page (frees most of its memory and stops its scripts). WebView2 refuses
/// when the page can't be suspended (e.g. it's playing audio) and resumes it when it's shown again.
pub fn try_suspend(wv: &WebView) {
    if let Ok(core) = wv.webview().cast::<ICoreWebView2_3>() {
        let done = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
        unsafe {
            let _ = core.TrySuspend(&done);
        }
    }
}
