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

/// Sites where ad blocking is off, shared with every tab's blocker.
pub type AdblockOff = std::sync::Arc<std::sync::RwLock<std::collections::HashSet<String>>>;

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
