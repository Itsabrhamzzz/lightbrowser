//! Linux: WebKitGTK calls that wry doesn't wrap (content blocking, history state, favicons, zoom,
//! find-in-page…), plus X11/desktop helpers. The app runs as an X11 window (XWayland on Wayland)
//! with GTK forced to scale 1: pages are sized in physical pixels and the display scale is applied
//! as page zoom (see `scale.rs`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use webkit2gtk::{FindControllerExt, PrintOperationExt, UserContentManagerExt, WebContextExt, WebViewExt};
use wry::{WebView, WebViewExtUnix};

use super::{AdblockOff, Features};
use crate::{adblock, scale};

pub const FEATURES: Features = Features { extensions: false, pip: false, tear_off: false, drm: false };

/// Called first thing in `main`, before any window or webview exists.
pub fn init() {
    // SAFETY: called at the very start of `main`, before any other thread exists.
    unsafe {
        // Our window is an X11 window (XWayland on Wayland); GTK must talk to the same server.
        std::env::set_var("GDK_BACKEND", "x11");
        // GTK3 on X11 only scales by whole numbers; we size pages in physical pixels and zoom.
        std::env::set_var("GDK_SCALE", "1");
    }
    if let Err(e) = gtk::init() {
        eprintln!("GTK failed to start: {e}");
        std::process::exit(1);
    }
}

/// Most GTK events handled per frame, so a source that's always ready can't freeze the toolbar.
const PUMP_MAX: u32 = 200;

/// Run pending GTK work (page painting, input to pages, network callbacks, signals). Called every
/// frame. GTK only runs here, so a helper thread watches what GLib waits on (its file descriptors
/// and next timer) and wakes egui when there's work: pages stay live, and nothing repaints while
/// nothing happens.
pub fn pump(ctx: &eframe::egui::Context) {
    let mut n = 0;
    while n < PUMP_MAX && gtk::events_pending() {
        gtk::main_iteration_do(false);
        n += 1;
    }
    if n == PUMP_MAX {
        ctx.request_repaint(); // more to do next frame
        return;
    }
    let Some(set) = glib_wait_set() else { return };
    WAKER.with(|w| {
        let mut w = w.borrow_mut();
        let Some(w) = w.get_or_insert_with(|| Waker::start(ctx.clone())) else { return };
        if w.tx.send(set).is_ok() {
            use std::io::Write;
            let _ = (&w.interrupt).write(&[1]); // stop waiting on the old set
        }
    });
}

use gtk::glib::ffi::GPollFD;

/// What GLib would wait on right now: its file descriptors and the timeout until its next timer
/// (ms, -1 = none).
fn glib_wait_set() -> Option<(Vec<GPollFD>, i32)> {
    use gtk::glib::ffi::*;
    // SAFETY: the default context is owned by this (the GTK) thread; acquire/release bracket the
    // prepare + query, as GLib's own loop does before polling.
    unsafe {
        let mc = g_main_context_default();
        if g_main_context_acquire(mc) == 0 {
            return None;
        }
        let mut priority = 0;
        g_main_context_prepare(mc, &mut priority);
        let mut fds = vec![GPollFD { fd: 0, events: 0, revents: 0 }; 32];
        let mut timeout = -1;
        let mut n = g_main_context_query(mc, priority, &mut timeout, fds.as_mut_ptr(), fds.len() as i32);
        if n as usize > fds.len() {
            fds.resize(n as usize, GPollFD { fd: 0, events: 0, revents: 0 });
            timeout = -1;
            n = g_main_context_query(mc, priority, &mut timeout, fds.as_mut_ptr(), fds.len() as i32);
        }
        g_main_context_release(mc);
        fds.truncate(n.max(0) as usize);
        Some((fds, timeout))
    }
}

/// The helper thread that waits on GLib's behalf.
struct Waker {
    tx: std::sync::mpsc::Sender<(Vec<GPollFD>, i32)>,
    /// Written to after sending a new set, to end a wait on the previous one.
    interrupt: std::os::unix::net::UnixStream,
}

thread_local! {
    static WAKER: RefCell<Option<Option<Waker>>> = const { RefCell::new(None) };
}

impl Waker {
    fn start(ctx: eframe::egui::Context) -> Option<Waker> {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let (interrupt, wake) = std::os::unix::net::UnixStream::pair().ok()?;
        interrupt.set_nonblocking(true).ok()?;
        wake.set_nonblocking(true).ok()?;
        let (tx, rx) = std::sync::mpsc::channel::<(Vec<GPollFD>, i32)>();
        std::thread::Builder::new()
            .name("glib-waker".into())
            .spawn(move || {
                let mut current = None;
                loop {
                    if current.is_none() {
                        match rx.recv() {
                            Ok(set) => current = Some(set),
                            Err(_) => return,
                        }
                    }
                    while let Ok(newer) = rx.try_recv() {
                        current = Some(newer);
                    }
                    // Interrupts sent so far belong to sets already taken.
                    let mut buf = [0u8; 64];
                    while matches!((&wake).read(&mut buf), Ok(n) if n > 0) {}
                    let Some((fds, timeout)) = &current else { continue };
                    let mut fds = fds.clone();
                    fds.push(GPollFD { fd: wake.as_raw_fd(), events: gtk::glib::ffi::G_IO_IN as u16, revents: 0 });
                    // SAFETY: `fds` is a valid array of `len` entries for the duration of the call.
                    let ready = unsafe { gtk::glib::ffi::g_poll(fds.as_mut_ptr(), fds.len() as u32, *timeout) };
                    let glib_ready = fds[..fds.len() - 1].iter().any(|f| f.revents != 0);
                    if ready > 0 && !glib_ready {
                        continue; // only interrupted: a newer set is waiting
                    }
                    // GLib has work (or its timer is due): run a frame, which pumps GTK and sends
                    // the next set.
                    ctx.request_repaint();
                    current = None;
                }
            })
            .ok()?;
        Some(Waker { tx, interrupt })
    }
}

fn spawn(program: &str, arg: &std::ffi::OsStr) {
    if let Err(e) = std::process::Command::new(program).arg(arg).spawn() {
        eprintln!("could not run {program}: {e}");
    }
}

/// Open a file with its default app, or open its folder (`reveal`).
pub fn open_path(path: &Path, reveal: bool) {
    let target = if reveal { path.parent().unwrap_or(path) } else { path };
    spawn("xdg-open", target.as_os_str());
}

/// Open a web address in the system's default browser.
pub fn open_external(url: &str) {
    spawn("xdg-open", url.as_ref());
}

// --- Display scale ---------------------------------------------------------------------------

thread_local! {
    /// The window's current pixels-per-point; pages get it as extra zoom.
    static SCALE: Cell<f64> = const { Cell::new(1.0) };
}

/// Remember the window's display scale. Returns true when it changed (the caller re-applies each
/// tab's zoom and re-lays out the pages).
pub fn set_scale(ppp: f32) -> bool {
    let ppp = f64::from(ppp);
    SCALE.with(|s| {
        let changed = (s.get() - ppp).abs() > 1e-6;
        s.set(ppp);
        changed
    })
}

/// A page rectangle (egui points) as webview bounds: physical pixels, which with GTK at scale 1
/// are also GTK's units.
pub fn page_bounds(rect: eframe::egui::Rect, ppp: f32) -> wry::Rect {
    let (x, y, w, h) = scale::physical_rect(rect.left(), rect.top(), rect.width(), rect.height(), ppp);
    wry::Rect { position: wry::dpi::PhysicalPosition::new(x, y).into(), size: wry::dpi::PhysicalSize::new(w, h).into() }
}

pub fn set_zoom(wv: &WebView, factor: f64) {
    wv.webview().set_zoom_level(scale::engine_zoom(factor, SCALE.with(Cell::get)));
}

/// Report the user's zoom (without the display scale) whenever it changes.
pub fn on_zoom(wv: &WebView, notify: impl Fn(f64) + 'static) {
    wv.webview().connect_zoom_level_notify(move |w| notify(scale::user_zoom(w.zoom_level(), SCALE.with(Cell::get))));
}

// --- Ad blocking -----------------------------------------------------------------------------

/// The compiled content-blocker rules, shared by every tab.
struct Blocker {
    /// The per-site exceptions the current (or compiling) rules were built for.
    off: Vec<String>,
    filter: Option<Filter>,
    /// Tabs waiting for the rules that are compiling now, with what to do once they're in.
    waiting: Vec<(webkit2gtk::WebView, Then)>,
}

/// An owned `WebKitUserContentFilter` (a boxed type the safe bindings don't wrap).
struct Filter(*mut webkit2gtk_sys::WebKitUserContentFilter);

impl Drop for Filter {
    fn drop(&mut self) {
        // SAFETY: we own one reference, taken from `save_finish`.
        unsafe { webkit2gtk_sys::webkit_user_content_filter_unref(self.0) }
    }
}

thread_local! {
    static BLOCKER: RefCell<Blocker> = const { RefCell::new(Blocker { off: Vec::new(), filter: None, waiting: Vec::new() }) };
}

/// What a tab does once it has the current rules.
enum Then {
    Nothing,
    /// Run a script (e.g. a reload after the shield was toggled).
    Run(&'static str),
    /// Load the tab's first page.
    Load(String),
}

/// Put `filter` (if any) in place of the tab's current rules, then do `then`.
fn apply_filter(wk: &webkit2gtk::WebView, filter: Option<&Filter>, then: Then) {
    if let (Some(ucm), Some(filter)) = (wk.user_content_manager(), filter) {
        ucm.remove_all_filters();
        let raw: *mut webkit2gtk_sys::WebKitUserContentManager = ucm.to_glib_none().0;
        // SAFETY: both pointers are live; the manager takes its own reference to the filter.
        unsafe { webkit2gtk_sys::webkit_user_content_manager_add_filter(raw, filter.0) }
    }
    match then {
        Then::Nothing => {}
        Then::Run(js) => wk.evaluate_javascript(js, None, None, None::<&gtk::gio::Cancellable>, |_| {}),
        Then::Load(url) => wk.load_uri(&url),
    }
}

/// Block ads and trackers with WebKit's content blocker. Per-site exceptions are rules inside the
/// compiled list, so `page_host` isn't needed here.
pub fn install_blocker(wv: &WebView, _page_host: std::sync::Arc<std::sync::Mutex<String>>, off: AdblockOff) {
    refresh_blocker(wv, &off, None);
}

/// Give this tab the rules for the current per-site exceptions (compiling them if the list
/// changed), then run `then_run` (e.g. a reload, so the page loads under the new rules).
pub fn refresh_blocker(wv: &WebView, off: &AdblockOff, then_run: Option<&'static str>) {
    let wk = wv.webview();
    let then_run = then_run.map_or(Then::Nothing, Then::Run);
    let mut sites: Vec<String> = off.read().map(|s| s.iter().cloned().collect()).unwrap_or_default();
    sites.sort();
    BLOCKER.with(|b| {
        let mut b = b.borrow_mut();
        if b.off == sites && !b.waiting.is_empty() {
            b.waiting.push((wk, then_run)); // the right rules are compiling
        } else if b.off == sites && b.filter.is_some() {
            apply_filter(&wk, b.filter.as_ref(), then_run);
        } else {
            b.off = sites.clone();
            b.waiting.push((wk, then_run));
            compile(&sites);
        }
    });
}

fn compile(sites: &[String]) {
    let dir = crate::store::dir().join("content-filters");
    let _ = std::fs::create_dir_all(&dir);
    let json = adblock::content_blocker_json(sites);
    let Ok(dir) = std::ffi::CString::new(dir.to_string_lossy().into_owned()) else { return };
    let id = c"lightbrowser-adblock";
    // Hand the site list to the callback so a result for an older list can be recognised.
    let tag = Box::into_raw(Box::new(sites.to_vec()));
    // SAFETY: plain GObject/GBytes calls; `store` and `bytes` are released here after `save` took
    // its own references, and `tag` is reclaimed exactly once in `saved`.
    unsafe {
        let store = webkit2gtk_sys::webkit_user_content_filter_store_new(dir.as_ptr());
        let bytes = gtk::glib::ffi::g_bytes_new(json.as_ptr().cast(), json.len());
        webkit2gtk_sys::webkit_user_content_filter_store_save(
            store,
            id.as_ptr(),
            bytes,
            std::ptr::null_mut(),
            Some(saved),
            tag.cast(),
        );
        gtk::glib::ffi::g_bytes_unref(bytes);
        gtk::glib::gobject_ffi::g_object_unref(store.cast());
    }
}

unsafe extern "C" fn saved(
    source: *mut gtk::glib::gobject_ffi::GObject,
    result: *mut gtk::gio::ffi::GAsyncResult,
    tag: gtk::glib::ffi::gpointer,
) {
    // SAFETY: `tag` is the Box leaked in `compile`; `source` is the store the save ran on.
    let sites = unsafe { Box::from_raw(tag.cast::<Vec<String>>()) };
    let mut error = std::ptr::null_mut();
    let raw = unsafe { webkit2gtk_sys::webkit_user_content_filter_store_save_finish(source.cast(), result, &mut error) };
    if !error.is_null() {
        let e: gtk::glib::Error = unsafe { gtk::glib::translate::from_glib_full(error) };
        eprintln!("ad-block rules failed to compile: {e}");
    }
    let filter = (!raw.is_null()).then_some(Filter(raw));
    BLOCKER.with(|b| {
        let mut b = b.borrow_mut();
        if b.off != *sites {
            return; // a newer list is compiling; its result will apply
        }
        // On a failed compile the tabs keep their old rules but still run their scripts.
        let filter = filter.or(b.filter.take());
        for (wk, then) in std::mem::take(&mut b.waiting) {
            apply_filter(&wk, filter.as_ref(), then);
        }
        b.filter = filter;
    });
}

/// Load a new tab's first page once it has the ad-block rules (they compile asynchronously when
/// the browser starts or the per-site list changes), so pages never load unblocked.
pub fn load_after_blocker(wv: &WebView, url: &str) {
    let wk = wv.webview();
    BLOCKER.with(|b| {
        let mut b = b.borrow_mut();
        if b.waiting.iter().any(|(w, _)| *w == wk) {
            b.waiting.push((wk, Then::Load(url.to_string())));
        } else {
            wk.load_uri(url);
        }
    });
}

// --- Page state ------------------------------------------------------------------------------

/// Report (can_go_back, can_go_forward) whenever the tab's history may have changed.
pub fn on_history(wv: &WebView, notify: impl Fn(bool, bool) + 'static) {
    let notify = Rc::new(notify);
    let n = notify.clone();
    let wk = wv.webview();
    wk.connect_uri_notify(move |w| n(w.can_go_back(), w.can_go_forward()));
    wk.connect_load_changed(move |w, _| notify(w.can_go_back(), w.can_go_forward()));
}

/// Report when this tab's page is clicked (iframes included). Not GTK's focus-in: under X11 the
/// page's window also gets that when the pointer merely moves over it.
pub fn on_focus(wv: &WebView, notify: impl Fn() + 'static) {
    wv.webview().connect_button_press_event(move |_, _| {
        notify();
        gtk::glib::Propagation::Proceed
    });
}

/// Report when the page enters or leaves fullscreen (video fullscreen etc.). Our own window logic
/// does the fullscreening; WebKit's default only targets its embedded container, which the window
/// manager ignores.
pub fn on_fullscreen(wv: &WebView, notify: impl Fn(bool) + 'static) {
    let notify = Rc::new(notify);
    let n = notify.clone();
    let wk = wv.webview();
    wk.connect_enter_fullscreen(move |_| {
        n(true);
        false
    });
    wk.connect_leave_fullscreen(move |_| {
        notify(false);
        false
    });
}

/// Report (playing audio, muted) whenever either changes.
pub fn on_audio(wv: &WebView, notify: impl Fn(bool, bool) + Clone + 'static) {
    let n = notify.clone();
    let wk = wv.webview();
    wk.connect_is_playing_audio_notify(move |w| n(w.is_playing_audio(), w.is_muted()));
    wk.connect_is_muted_notify(move |w| notify(w.is_playing_audio(), w.is_muted()));
}

pub fn set_muted(wv: &WebView, muted: bool) {
    wv.webview().set_is_muted(muted);
}

/// Report the page's favicon as PNG bytes (empty when the page has none). Enables the context's
/// favicon database, which only works before the context loads anything (see `open_tab`).
pub fn on_favicon(wv: &WebView, notify: impl Fn(Vec<u8>) + Clone + 'static) {
    thread_local!(static ENABLED: Cell<bool> = const { Cell::new(false) });
    let wk = wv.webview();
    if !ENABLED.with(|e| e.replace(true)) {
        if let Some(ctx) = wk.context() {
            ctx.set_favicon_database_directory(None);
        }
    }
    wk.connect_favicon_notify(move |w| notify(w.favicon().and_then(|s| surface_png(&s)).unwrap_or_default()));
}

/// Draw a cairo surface into an RGBA image and encode it as PNG.
fn surface_png(surface: &gtk::cairo::Surface) -> Option<Vec<u8>> {
    use gtk::cairo::{Context, Format, ImageSurface};
    // Paint onto an image of the favicon's own size (32×32 if it isn't an image surface).
    let src = ImageSurface::try_from(surface.clone()).ok();
    let (w, h) = src.as_ref().map(|s| (s.width(), s.height())).unwrap_or((32, 32));
    if w <= 0 || h <= 0 {
        return None;
    }
    let img = ImageSurface::create(Format::ARgb32, w, h).ok()?;
    {
        let cr = Context::new(&img).ok()?;
        cr.set_source_surface(surface, 0.0, 0.0).ok()?;
        cr.paint().ok()?;
    }
    let stride = img.stride() as usize;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    img.with_data(|data| {
        for row in data.chunks(stride).take(h as usize) {
            for px in row[..w as usize * 4].chunks_exact(4) {
                // Native-endian premultiplied ARGB32 → straight RGBA.
                let [b, g, r, a] = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]).to_le_bytes();
                let un = |c: u8| if a == 0 { 0 } else { ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)) as u8 };
                rgba.extend_from_slice(&[un(r), un(g), un(b), a]);
            }
        }
    })
    .ok()?;
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    let mut out = std::io::Cursor::new(Vec::new());
    buf.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

pub fn go_back(wv: &WebView) {
    wv.webview().go_back();
}

pub fn go_forward(wv: &WebView) {
    wv.webview().go_forward();
}

/// Open the print dialog for the page.
pub fn print(wv: &WebView) {
    let op = webkit2gtk::PrintOperation::new(&wv.webview());
    op.run_dialog(None::<&gtk::Window>);
}

// --- Find in page ----------------------------------------------------------------------------

/// Find state per tab. WebKit reports the match count but not which match is active, so the
/// active index is counted here.
struct Find {
    index: Cell<i32>,
    count: Cell<i32>,
    notify: Box<dyn Fn(i32, i32)>,
}

impl Find {
    fn report(&self) {
        (self.notify)(self.index.get(), self.count.get());
    }
}

const FIND_DATA: &str = "lb-find";
const FIND_MAX: u32 = 1000;

fn find_state(wk: &webkit2gtk::WebView) -> Option<Rc<Find>> {
    // SAFETY: only `on_find` stores this key, always as `Rc<Find>`.
    unsafe { wk.data::<Rc<Find>>(FIND_DATA).map(|p| p.as_ref().clone()) }
}

fn find_options() -> u32 {
    (webkit2gtk::FindOptions::CASE_INSENSITIVE | webkit2gtk::FindOptions::WRAP_AROUND).bits()
}

/// Report (active match number from 1, match count) while a find session runs.
pub fn on_find(wv: &WebView, notify: impl Fn(i32, i32) + 'static) {
    let wk = wv.webview();
    let state = Rc::new(Find { index: Cell::new(0), count: Cell::new(0), notify: Box::new(notify) });
    // SAFETY: stored once per webview under our own key, read back as the same type.
    unsafe { wk.set_data(FIND_DATA, state.clone()) };
    let Some(fc) = wk.find_controller() else { return };
    let (s1, s2) = (state.clone(), state);
    fc.connect_counted_matches(move |_, n| {
        s1.count.set(n.min(i32::MAX as u32) as i32);
        s1.report();
    });
    fc.connect_failed_to_find_text(move |_| {
        s2.index.set(0);
        s2.count.set(0);
        s2.report();
    });
}

/// Start (or restart) a find for `term`, highlighting every match.
pub fn find_start(wv: &WebView, term: &str) -> bool {
    let wk = wv.webview();
    let (Some(fc), Some(state)) = (wk.find_controller(), find_state(&wk)) else { return false };
    state.index.set(1);
    fc.search(term, find_options(), FIND_MAX);
    fc.count_matches(term, find_options(), FIND_MAX);
    true
}

pub fn find_step(wv: &WebView, forward: bool) {
    let wk = wv.webview();
    let (Some(fc), Some(state)) = (wk.find_controller(), find_state(&wk)) else { return };
    let n = state.count.get();
    if n <= 0 {
        return;
    }
    let i = state.index.get();
    state.index.set(if forward { i % n + 1 } else { (i + n - 2).rem_euclid(n) + 1 });
    if forward {
        fc.search_next();
    } else {
        fc.search_previous();
    }
    state.report();
}

pub fn find_stop(wv: &WebView) {
    let wk = wv.webview();
    if let Some(fc) = wk.find_controller() {
        fc.search_finish();
    }
    if let Some(state) = find_state(&wk) {
        state.index.set(0);
        state.count.set(0);
    }
}

// --- Desktop ---------------------------------------------------------------------------------

/// The user's Downloads folder (XDG), falling back to ~/Downloads.
pub fn downloads_dir() -> PathBuf {
    gtk::glib::user_special_dir(gtk::glib::UserDirectory::Downloads)
        .unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Downloads"))
}

/// Raise the page's container window above its siblings (used for the dropdown panel).
pub fn bring_to_front(wv: &WebView) {
    if let Some(w) = wv.webview().toplevel().and_then(|t| t.window()) {
        w.raise();
    }
}

/// The X11 id of our main window (to hand keyboard focus back to it).
pub fn window_id(window: &impl wry::raw_window_handle::HasWindowHandle) -> Option<isize> {
    use wry::raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as isize),
        _ => None,
    }
}

/// Give keyboard focus back to our own window. wry's `focus_parent` only focuses the page's
/// container window, so typing would still not reach the address bar.
pub fn focus_window(id: Option<isize>) {
    use x11_dl::xlib;
    thread_local!(static X: RefCell<Option<(xlib::Xlib, *mut xlib::Display)>> = const { RefCell::new(None) });
    let Some(id) = id else { return };
    X.with(|x| {
        let mut x = x.borrow_mut();
        if x.is_none() {
            let Ok(lib) = xlib::Xlib::open() else { return };
            // SAFETY: opens our own connection to the default display (kept for the process).
            let display = unsafe { (lib.XOpenDisplay)(std::ptr::null()) };
            if display.is_null() {
                return;
            }
            *x = Some((lib, display));
        }
        if let Some((lib, display)) = x.as_ref() {
            // SAFETY: `display` is live; a bad window id only produces an X error, not UB.
            unsafe {
                (lib.XSetInputFocus)(*display, id as xlib::Window, xlib::RevertToParent, xlib::CurrentTime);
                (lib.XFlush)(*display);
            }
        }
    });
}

// No Linux equivalent: kept so the shared code needs no `cfg`s.

pub fn toggle_pip(_wv: &WebView) {}

pub fn round_corners(_wv: &WebView, _w: i32, _h: i32, _radius: i32) {}

pub fn tint_title_bar(_window: &impl wry::raw_window_handle::HasWindowHandle, _bg: [u8; 3], _text: [u8; 3], _dark: bool) {}

pub fn maximized_overhang(_dpi: u32) -> i32 {
    0
}

pub fn split_preview(_parent: isize, _rect: Option<[i32; 4]>, _color: [u8; 3]) {}

pub fn set_background(_wv: &WebView, _background: bool) {}

pub fn try_suspend(_wv: &WebView) {}
