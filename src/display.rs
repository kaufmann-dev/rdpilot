//! HiDPI math: the remote desktop always matches the window's physical pixels, so it is never
//! scaled and stays sharp.

use std::time::{Duration, Instant};

/// Desktop scale factors Windows accepts in the client core data and Display Control layouts.
const DESKTOP_SCALE_FACTORS: [u32; 12] =
    [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

/// Smallest and largest desktop side Display Control accepts (MS-RDPEDISP 2.2.2.2.1).
pub const MIN_SIDE: u32 = 200;
pub const MAX_SIDE: u32 = 8192;

/// How long the window size has to stay unchanged before the remote desktop follows it.
pub const RESIZE_DEBOUNCE: Duration = Duration::from_millis(250);

/// The remote desktop layout requested for a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopLayout {
    pub width: u16,
    pub height: u16,
    /// Percent, one of [`DESKTOP_SCALE_FACTORS`].
    pub scale_factor: u32,
    /// Physical size in millimetres at 96 DPI times the scale, as Windows expects it.
    pub physical_size: (u32, u32),
}

impl DesktopLayout {
    /// The layout for a window of `physical_width` × `physical_height` device pixels shown at
    /// `pixels_per_point`.
    pub fn for_window(physical_width: u32, physical_height: u32, pixels_per_point: f32) -> Self {
        let (width, height) = remote_size(physical_width, physical_height);
        let scale_factor = desktop_scale_factor(pixels_per_point);
        Self {
            width,
            height,
            scale_factor,
            physical_size: physical_size_mm(width, height, scale_factor),
        }
    }

    /// A desktop of `width` × `height` pixels at 100 %, whatever the window's size.
    pub fn fixed(width: u32, height: u32) -> Self {
        let (width, height) = remote_size(width, height);
        Self {
            width,
            height,
            scale_factor: 100,
            physical_size: physical_size_mm(width, height, 100),
        }
    }

    pub fn device_scale_factor(&self) -> u32 {
        device_scale_factor(self.scale_factor)
    }
}

/// Clamps a window size to what Display Control accepts. The width is rounded down to an even
/// number because odd widths are rejected; the remaining column stays an unused border.
pub fn remote_size(physical_width: u32, physical_height: u32) -> (u16, u16) {
    let width = physical_width.clamp(MIN_SIDE, MAX_SIDE) & !1;
    let height = physical_height.clamp(MIN_SIDE, MAX_SIDE);
    (
        u16::try_from(width).unwrap_or(u16::MAX),
        u16::try_from(height).unwrap_or(u16::MAX),
    )
}

/// The supported desktop scale factor closest to the local one.
pub fn desktop_scale_factor(pixels_per_point: f32) -> u32 {
    let wanted = (pixels_per_point * 100.0).round();
    DESKTOP_SCALE_FACTORS
        .into_iter()
        .min_by(|a, b| {
            let da = (*a as f32 - wanted).abs();
            let db = (*b as f32 - wanted).abs();
            da.total_cmp(&db)
        })
        .unwrap_or(100)
}

/// Device scale factor (100, 140 or 180) that goes with a desktop scale factor.
pub fn device_scale_factor(desktop_scale_factor: u32) -> u32 {
    match desktop_scale_factor {
        0..=120 => 100,
        121..=160 => 140,
        _ => 180,
    }
}

/// Physical size Windows derives its DPI from: 96 DPI at 100 %, so 25.4 / 96 mm per pixel,
/// shrunk by the scale factor.
fn physical_size_mm(width: u16, height: u16, scale_factor: u32) -> (u32, u32) {
    let mm = |pixels: u16| {
        let value = f64::from(pixels) * 25.4 / 96.0 * 100.0 / f64::from(scale_factor.max(100));
        (value.round() as u32).max(10)
    };
    (mm(width), mm(height))
}

/// Rounds a position in points to the closest physical pixel, so a texture drawn there maps
/// texel to pixel without filtering.
pub fn snap_to_pixel(points: f32, pixels_per_point: f32) -> f32 {
    (points * pixels_per_point).round() / pixels_per_point
}

/// Waits until the wanted layout has been stable for [`RESIZE_DEBOUNCE`] before sending it.
#[derive(Debug, Default)]
pub struct ResizeDebouncer {
    current: Option<DesktopLayout>,
    pending: Option<(DesktopLayout, Instant)>,
}

impl ResizeDebouncer {
    /// Records the layout that was used to connect.
    pub fn connected(&mut self, layout: DesktopLayout) {
        self.current = Some(layout);
        self.pending = None;
    }

    /// Feeds the layout wanted now and returns one to send once it has settled.
    pub fn update(&mut self, wanted: DesktopLayout, now: Instant) -> Option<DesktopLayout> {
        if self.current == Some(wanted) {
            self.pending = None;
            return None;
        }
        match self.pending {
            Some((pending, since)) if pending == wanted => {
                if now.duration_since(since) >= RESIZE_DEBOUNCE {
                    self.current = Some(wanted);
                    self.pending = None;
                    return Some(wanted);
                }
            }
            _ => self.pending = Some((wanted, now)),
        }
        None
    }

    /// Whether a layout is waiting, so the caller schedules another frame.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_size_is_even_and_clamped() {
        assert_eq!(remote_size(1921, 1080), (1920, 1080));
        assert_eq!(remote_size(100, 50), (200, 200));
        assert_eq!(remote_size(10_000, 9_000), (8192, 8192));
        assert_eq!(remote_size(3840, 2160), (3840, 2160));
    }

    #[test]
    fn scale_factor_rounds_to_supported_values() {
        assert_eq!(desktop_scale_factor(1.0), 100);
        assert_eq!(desktop_scale_factor(1.25), 125);
        assert_eq!(desktop_scale_factor(1.33), 125);
        assert_eq!(desktop_scale_factor(2.0), 200);
        assert_eq!(desktop_scale_factor(2.7), 250);
        assert_eq!(desktop_scale_factor(6.0), 500);
        assert_eq!(device_scale_factor(100), 100);
        assert_eq!(device_scale_factor(150), 140);
        assert_eq!(device_scale_factor(200), 180);
    }

    #[test]
    fn layout_uses_physical_pixels() {
        let layout = DesktopLayout::for_window(3840, 2160, 2.0);
        assert_eq!(
            (layout.width, layout.height, layout.scale_factor),
            (3840, 2160, 200)
        );
        assert_eq!(layout.physical_size, (508, 286));
    }

    #[test]
    fn fixed_layout_runs_at_100_percent() {
        let layout = DesktopLayout::fixed(1921, 1080);
        assert_eq!(
            (layout.width, layout.height, layout.scale_factor),
            (1920, 1080, 100)
        );
        assert_eq!(layout.device_scale_factor(), 100);
        assert_eq!(layout.physical_size, (508, 286));
    }

    #[test]
    fn snapping_lands_on_device_pixels() {
        let ppp = 1.25;
        let snapped = snap_to_pixel(10.3, ppp);
        assert!(((snapped * ppp) - (snapped * ppp).round()).abs() < 1e-4);
    }

    #[test]
    fn debouncer_waits_for_a_stable_size() {
        let start = Instant::now();
        let a = DesktopLayout::for_window(1000, 800, 1.0);
        let b = DesktopLayout::for_window(1200, 800, 1.0);
        let mut debouncer = ResizeDebouncer::default();
        debouncer.connected(a);
        assert_eq!(debouncer.update(a, start), None);
        assert_eq!(debouncer.update(b, start), None);
        assert!(debouncer.is_pending());
        assert_eq!(
            debouncer.update(b, start + Duration::from_millis(100)),
            None
        );
        assert_eq!(debouncer.update(b, start + RESIZE_DEBOUNCE), Some(b));
        assert_eq!(debouncer.update(b, start + Duration::from_secs(1)), None);
    }
}
