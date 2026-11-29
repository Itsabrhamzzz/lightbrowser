//! LightBrowser's own pages (start page, history, menus…) are served by a custom protocol whose
//! address differs per engine: `http://lb.localhost/…` with WebView2, `lb://localhost/…` with
//! WebKitGTK. Everything that builds or recognises those addresses goes through here.

/// The address of one of our pages, as a `&'static str`: `local!("/history")`.
#[cfg(windows)]
macro_rules! local {
    ($path:literal) => {
        concat!("http://lb.localhost", $path)
    };
}
#[cfg(not(windows))]
macro_rules! local {
    ($path:literal) => {
        concat!("lb://localhost", $path)
    };
}

/// Start of every address of ours (no trailing slash).
pub const ORIGIN: &str = local!("");

/// Is `url` one of our own pages?
pub fn is_local(url: &str) -> bool {
    url.starts_with(ORIGIN)
}

/// Did a request (IPC message, page load) come from one of our pages? WebView2 serves them on
/// host `lb.localhost`; WebKitGTK on scheme `lb` — and there only the scheme counts, since any
/// website could be served from `localhost`.
pub fn is_local_request_for(windows: bool, scheme: Option<&str>, host: Option<&str>) -> bool {
    if windows { host == Some("lb.localhost") } else { scheme == Some("lb") }
}

pub fn is_local_request(uri: &wry::http::Uri) -> bool {
    is_local_request_for(cfg!(windows), uri.scheme_str(), uri.host())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_requests_by_platform() {
        // Review Focus 1: on Linux only the `lb` scheme is ours, never a website on localhost.
        assert!(is_local_request_for(true, Some("http"), Some("lb.localhost")));
        assert!(!is_local_request_for(true, Some("http"), Some("localhost")));
        assert!(is_local_request_for(false, Some("lb"), Some("localhost")));
        assert!(!is_local_request_for(false, Some("http"), Some("localhost")));
        assert!(!is_local_request_for(false, Some("https"), Some("lb.localhost")));
    }

    #[test]
    fn local_urls() {
        assert!(is_local(&format!("{ORIGIN}/history")));
        assert!(!is_local("https://example.com/"));
    }
}
