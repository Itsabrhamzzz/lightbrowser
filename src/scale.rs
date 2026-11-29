//! Display-scale maths. On Linux the pages (GTK3 under X11) can only scale by whole numbers, so we
//! run GTK at scale 1, size pages in physical pixels, and apply the display scale as page zoom.
#![cfg_attr(windows, allow(dead_code))] // only Linux uses these

/// A rectangle in egui points → physical pixels (x, y, width, height), rounded to the nearest pixel.
pub fn physical_rect(x: f32, y: f32, w: f32, h: f32, ppp: f32) -> (i32, i32, u32, u32) {
    let px = |v: f32| (v * ppp).round();
    (px(x) as i32, px(y) as i32, px(w).max(0.0) as u32, px(h).max(0.0) as u32)
}

/// The zoom to give the engine: the user's zoom times the display scale.
pub fn engine_zoom(user_zoom: f64, ppp: f64) -> f64 {
    user_zoom * ppp
}

/// The user's zoom back from the engine's zoom (what the zoom badge shows).
pub fn user_zoom(engine_zoom: f64, ppp: f64) -> f64 {
    if ppp > 0.0 { engine_zoom / ppp } else { engine_zoom }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_rect_fractional() {
        // Review Focus 3
        assert_eq!(physical_rect(8.0, 100.0, 1000.0, 600.0, 1.25), (10, 125, 1250, 750));
        assert_eq!(physical_rect(8.0, 100.0, 1000.0, 600.0, 1.0), (8, 100, 1000, 600));
    }

    #[test]
    fn zoom_round_trip() {
        assert!((engine_zoom(1.1, 1.25) - 1.375).abs() < 1e-9);
        assert!((user_zoom(engine_zoom(0.9, 1.5), 1.5) - 0.9).abs() < 1e-9);
    }
}
