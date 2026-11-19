//! The tray icon on Windows. macOS tints a template image for the menu bar
//! and lays a dot view over it; Windows does neither, so the icon is drawn
//! here: the template's glyph in the taskbar's colour, scaled to the tray's
//! size, with the status dot in its top-right corner.

use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};

use super::theme::taskbar_is_light;
use crate::platform::StatusDot;

/// The tray icon for `dot`, from the square template (black + alpha):
/// `(rgba, size)`. Cheap enough to call twice a second, which also picks up
/// a change of the taskbar's colour or of the display scale.
pub fn tray_icon(template: &[u8], template_size: u32, dot: Option<StatusDot>) -> Option<(Vec<u8>, u32)> {
    let size = (unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16)) as u32;
    Some((draw(template, template_size, size, taskbar_is_light(), dot), size))
}

/// Status colours that hold up on light and dark taskbars (Fluent's pale
/// red for dark surfaces read as pink at this size).
fn dot_color(dot: StatusDot, light: bool) -> [u8; 3] {
    match (dot, light) {
        (StatusDot::Green, true) => [0x10, 0x89, 0x3e],
        (StatusDot::Green, false) => [0x6c, 0xcb, 0x5f],
        (StatusDot::Red, true) => [0xd1, 0x34, 0x38],
        (StatusDot::Red, false) => [0xff, 0x6b, 0x6b],
    }
}

/// How much of the source interval `[from, to)` each source pixel covers.
fn weights(from: f64, to: f64) -> impl Iterator<Item = (usize, f64)> {
    let first = from.floor() as usize;
    let last = (to.ceil() as usize).max(first + 1);
    (first..last).map(move |pixel| {
        let covered = (to.min(pixel as f64 + 1.0) - from.max(pixel as f64)).max(0.0);
        (pixel, covered)
    })
}

/// The template's alpha, scaled from `source`² to `target`² pixels by
/// averaging the area each target pixel covers.
fn scaled_alpha(template: &[u8], source: u32, target: u32) -> Vec<f64> {
    let (source, target) = (source as usize, target as usize);
    let scale = source as f64 / target as f64;
    let alpha = |x: usize, y: usize| template[(y * source + x) * 4 + 3] as f64 / 255.0;
    let mut out = vec![0.0; target * target];
    for ty in 0..target {
        for tx in 0..target {
            let mut sum = 0.0;
            for (y, wy) in weights(ty as f64 * scale, (ty + 1) as f64 * scale) {
                for (x, wx) in weights(tx as f64 * scale, (tx + 1) as f64 * scale) {
                    if x < source && y < source {
                        sum += alpha(x, y) * wx * wy;
                    }
                }
            }
            out[ty * target + tx] = (sum / (scale * scale)).clamp(0.0, 1.0);
        }
    }
    out
}

/// Draws the icon: the glyph in black (light taskbar) or white, and the dot
/// with a transparent ring around it, so it stays apart from the glyph.
fn draw(template: &[u8], template_size: u32, size: u32, light: bool, dot: Option<StatusDot>) -> Vec<u8> {
    let glyph = scaled_alpha(template, template_size, size);
    let ink: [u8; 3] = if light { [0, 0, 0] } else { [0xff, 0xff, 0xff] };
    let s = size as f64;
    // A third of the icon, in its top-right corner (as on macOS).
    let radius = s * 0.17;
    let gap = s / 16.0;
    let (cx, cy) = (s - radius, radius);
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut alpha = glyph[(y * size + x) as usize];
            let mut color = ink;
            if let Some(dot) = dot {
                let distance = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
                let ring = (radius + gap - distance + 0.5).clamp(0.0, 1.0);
                let fill = (radius - distance + 0.5).clamp(0.0, 1.0);
                alpha *= 1.0 - ring;
                if fill > 0.0 {
                    // The dot over what is left of the glyph (non-premultiplied).
                    let dot_color = dot_color(dot, light);
                    let total = fill + alpha * (1.0 - fill);
                    for (channel, (&d, &g)) in color.iter_mut().zip(dot_color.iter().zip(ink.iter())) {
                        *channel = ((d as f64 * fill + g as f64 * alpha * (1.0 - fill)) / total).round() as u8;
                    }
                    alpha = total;
                }
            }
            rgba.extend_from_slice(&color);
            rgba.push((alpha * 255.0).round() as u8);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square template whose left half is ink.
    fn half(size: u32) -> Vec<u8> {
        (0..size * size).flat_map(|i| [0, 0, 0, if i % size < size / 2 { 255 } else { 0 }]).collect()
    }

    fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn the_glyph_is_scaled_by_area() {
        let alpha = scaled_alpha(&half(36), 36, 16);
        assert_eq!(alpha.len(), 256);
        assert!((alpha[0] - 1.0).abs() < 1e-9, "inside the ink");
        assert!(alpha[15].abs() < 1e-9, "outside the ink");
        let total: f64 = alpha.iter().sum();
        assert!((total - 128.0).abs() < 1e-6, "half of the area stays inked: {total}");
    }

    #[test]
    fn the_glyph_takes_the_taskbar_colour() {
        let dark = draw(&half(36), 36, 16, false, None);
        let light = draw(&half(36), 36, 16, true, None);
        assert_eq!(pixel(&dark, 16, 0, 8), [255, 255, 255, 255]);
        assert_eq!(pixel(&light, 16, 0, 8), [0, 0, 0, 255]);
        assert_eq!(pixel(&dark, 16, 15, 15)[3], 0);
    }

    #[test]
    fn the_dot_sits_top_right_with_a_gap() {
        let solid: Vec<u8> = (0..36 * 36).flat_map(|_| [0, 0, 0, 255]).collect();
        let icon = draw(&solid, 36, 16, false, Some(StatusDot::Red));
        // The dot's centre: Fluent red on a dark taskbar.
        assert_eq!(pixel(&icon, 16, 13, 2), [0xff, 0x6b, 0x6b, 255]);
        // Just outside the dot the glyph is cut away, further out it is back.
        let ring = pixel(&icon, 16, 9, 2);
        assert!(ring[3] < 255, "ring {ring:?}");
        assert_eq!(pixel(&icon, 16, 4, 12), [255, 255, 255, 255]);
        // No dot: nothing is cut.
        let plain = draw(&solid, 36, 16, false, None);
        assert_eq!(pixel(&plain, 16, 13, 2), [255, 255, 255, 255]);
    }

    #[test]
    fn green_differs_for_light_and_dark_taskbars() {
        let solid: Vec<u8> = (0..36 * 36).flat_map(|_| [0, 0, 0, 0]).collect();
        let dark = draw(&solid, 36, 24, false, Some(StatusDot::Green));
        let light = draw(&solid, 36, 24, true, Some(StatusDot::Green));
        assert_eq!(pixel(&dark, 24, 19, 4), [0x6c, 0xcb, 0x5f, 255]);
        assert_eq!(pixel(&light, 24, 19, 4), [0x10, 0x89, 0x3e, 255]);
    }
}
