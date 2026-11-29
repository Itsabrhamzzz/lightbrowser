//! Everything that depends on the operating system or the web engine: WebView2 on Windows,
//! WebKitGTK on Linux. Both modules expose the same functions, so the rest of the app is shared.

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

/// What this platform's engine can do; the UI hides what it can't.
#[allow(dead_code)] // each platform reads the fields it needs
pub struct Features {
    /// Chrome extensions (WebView2 profile extensions).
    pub extensions: bool,
    /// Picture-in-picture.
    pub pip: bool,
    /// Dragging a tab out into its own window.
    pub tear_off: bool,
    /// The engine plays DRM-protected video (Netflix, Spotify…).
    pub drm: bool,
}

/// Split-view drag preview: only drawn natively on Windows; elsewhere the divider just moves live.
#[cfg(not(windows))]
pub fn window_id(_window: &impl wry::raw_window_handle::HasWindowHandle) -> Option<isize> {
    None
}
#[cfg(not(windows))]
pub fn split_preview(_parent: isize, _rect: Option<[i32; 4]>, _color: [u8; 3]) {}

#[cfg(not(windows))]
pub fn set_background(_wv: &wry::WebView, _background: bool) {}
#[cfg(not(windows))]
pub fn try_suspend(_wv: &wry::WebView) {}
