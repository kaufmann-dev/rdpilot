//! Screenshots for the agent: sized so the model sees exactly the pixels whose coordinates it
//! sends back, with the remote cursor drawn in.

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use thiserror::Error;

use crate::framebuffer::{Framebuffer, Rect};

/// Claude's image tokens are 28 × 28 pixel patches.
const PATCH: u32 = 28;

/// Image limits of the model the agent runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageTier {
    /// Claude 4.7 and later: 2576 px long edge, 4784 visual tokens.
    #[default]
    High,
    /// Older models: 1568 px long edge, 1568 visual tokens.
    Standard,
}

impl ImageTier {
    pub fn limits(self) -> (u32, u32) {
        match self {
            Self::High => (2576, 4784),
            Self::Standard => (1568, 1568),
        }
    }
}

impl std::str::FromStr for ImageTier {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "high" => Ok(Self::High),
            "standard" => Ok(Self::Standard),
            other => Err(format!(
                "unknown image tier `{other}`, use `high` or `standard`"
            )),
        }
    }
}

/// Size limits for screenshots: the model tier plus a box (long side × short side).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScreenshotLimits {
    pub tier: ImageTier,
    pub max_long: u32,
    pub max_short: u32,
}

impl Default for ScreenshotLimits {
    fn default() -> Self {
        Self {
            tier: ImageTier::High,
            max_long: 1920,
            max_short: 1080,
        }
    }
}

impl ScreenshotLimits {
    /// The screenshot size for an image of `width` × `height`.
    pub fn fit(&self, width: u32, height: u32) -> (u32, u32) {
        let (boxed_width, boxed_height) = fit_box(width, height, self.max_long, self.max_short);
        let (max_edge, max_tokens) = self.tier.limits();
        model_size(boxed_width, boxed_height, max_edge, max_tokens)
    }
}

/// Largest aspect-preserving size within a long × short box, never larger than the input.
fn fit_box(width: u32, height: u32, max_long: u32, max_short: u32) -> (u32, u32) {
    let (long, short) = if width >= height {
        (width, height)
    } else {
        (height, width)
    };
    if long <= max_long && short <= max_short {
        return (width, height);
    }
    let scale =
        (f64::from(max_long) / f64::from(long)).min(f64::from(max_short) / f64::from(short));
    let fit = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    (fit(width), fit(height))
}

/// The size Claude resizes an image to, ported from the documented algorithm (Python's
/// `round`, half to even, included), so a screenshot of this size is never resized again.
pub fn model_size(width: u32, height: u32, max_edge: u32, max_tokens: u32) -> (u32, u32) {
    let fits = |w: u32, h: u32| {
        let (pw, ph) = (w.div_ceil(PATCH), h.div_ceil(PATCH));
        pw * PATCH <= max_edge && ph * PATCH <= max_edge && pw * ph <= max_tokens
    };
    if fits(width, height) {
        return (width, height);
    }
    if height > width {
        let (h, w) = model_size(height, width, max_edge, max_tokens);
        return (w, h);
    }
    let aspect = f64::from(width) / f64::from(height);
    let (mut lo, mut hi) = (1, width);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if fits(mid, round_half_even(f64::from(mid) / aspect).max(1)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo, round_half_even(f64::from(lo) / aspect).max(1))
}

fn round_half_even(value: f64) -> u32 {
    let floor = value.floor();
    let diff = value - floor;
    let rounded = if diff > 0.5 || (diff == 0.5 && floor % 2.0 != 0.0) {
        floor + 1.0
    } else {
        floor
    };
    rounded as u32
}

/// Maps between the remote desktop and the screenshot the agent sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenshotSpace {
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub width: u32,
    pub height: u32,
}

impl ScreenshotSpace {
    pub fn new(desktop_width: u32, desktop_height: u32, limits: &ScreenshotLimits) -> Self {
        let (width, height) = limits.fit(desktop_width.max(1), desktop_height.max(1));
        Self {
            desktop_width,
            desktop_height,
            width,
            height,
        }
    }

    /// Maps pixel centres onto each other; exact halves round to even.
    fn map(value: f64, from: u32, to: u32) -> u32 {
        let scaled = (value + 0.5) * f64::from(to) / f64::from(from.max(1)) - 0.5;
        round_half_even(scaled.max(0.0)).min(to.saturating_sub(1))
    }

    /// Screenshot pixel to desktop pixel (clamped to the desktop).
    pub fn to_desktop(&self, x: i64, y: i64) -> (u32, u32) {
        (
            Self::map(x as f64, self.width, self.desktop_width),
            Self::map(y as f64, self.height, self.desktop_height),
        )
    }

    /// Desktop pixel to screenshot pixel.
    pub fn from_desktop(&self, x: u32, y: u32) -> (u32, u32) {
        (
            Self::map(f64::from(x), self.desktop_width, self.width),
            Self::map(f64::from(y), self.desktop_height, self.height),
        )
    }

    /// A `[x0, y0, x1, y1]` screenshot region as a desktop rectangle.
    pub fn region_to_desktop(&self, region: [i64; 4]) -> Option<Rect> {
        let [x0, y0, x1, y1] = region;
        let (left, right) = (x0.min(x1).max(0), x0.max(x1).max(0));
        let (top, bottom) = (y0.min(y1).max(0), y0.max(y1).max(0));
        let kx = f64::from(self.desktop_width) / f64::from(self.width.max(1));
        let ky = f64::from(self.desktop_height) / f64::from(self.height.max(1));
        let dx0 = (left as f64 * kx).floor() as u32;
        let dy0 = (top as f64 * ky).floor() as u32;
        let dx1 = ((right as f64 + 1.0) * kx).ceil() as u32;
        let dy1 = ((bottom as f64 + 1.0) * ky).ceil() as u32;
        Rect::new(dx0, dy0, dx1.saturating_sub(dx0), dy1.saturating_sub(dy0))
            .clip(self.desktop_width, self.desktop_height)
    }
}

/// The remote cursor to draw into screenshots: straight-alpha RGBA.
#[derive(Clone, Debug)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub hotspot_x: u32,
    pub hotspot_y: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum ScreenshotError {
    #[error("no picture from the remote desktop yet")]
    NoPicture,
    #[error("the region lies outside the screen")]
    EmptyRegion,
    #[error("could not scale the picture: {0}")]
    Resize(String),
    #[error("could not encode the picture: {0}")]
    Encode(#[from] png::EncodingError),
    #[error("the screenshot failed: {0}")]
    Failed(String),
}

/// A finished screenshot.
#[derive(Clone, Debug)]
pub struct Screenshot {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The pixels a screenshot shows, copied out of the framebuffer so that the slow part runs
/// without holding its lock.
#[derive(Debug)]
pub struct Capture {
    pixels: Vec<u32>,
    region: Rect,
}

impl Capture {
    /// Copies `region` (desktop pixels, `None` for everything).
    pub fn take(framebuffer: &Framebuffer, region: Option<Rect>) -> Result<Self, ScreenshotError> {
        if framebuffer.width() == 0 || framebuffer.height() == 0 {
            return Err(ScreenshotError::NoPicture);
        }
        let region = region.unwrap_or(Rect::new(0, 0, framebuffer.width(), framebuffer.height()));
        let (pixels, region) = framebuffer
            .copy_region(region)
            .ok_or(ScreenshotError::EmptyRegion)?;
        Ok(Self { pixels, region })
    }
}

/// Renders a capture into a PNG of at most `max_width` × `max_height`, keeping the aspect
/// ratio. With `upscale`, smaller regions are enlarged to fill that box, as `zoom` does.
pub fn render(
    capture: Capture,
    cursor: Option<(&CursorImage, u32, u32)>,
    max_width: u32,
    max_height: u32,
    upscale: bool,
) -> Result<Screenshot, ScreenshotError> {
    let Capture { pixels, region } = capture;
    let mut rgb = to_rgb(&pixels);
    if let Some((image, x, y)) = cursor {
        draw_cursor(&mut rgb, region, image, x, y);
    }

    let scale = (f64::from(max_width) / f64::from(region.width))
        .min(f64::from(max_height) / f64::from(region.height));
    let scale = if upscale { scale } else { scale.min(1.0) };
    let width = ((f64::from(region.width) * scale).round() as u32).clamp(1, max_width.max(1));
    let height = ((f64::from(region.height) * scale).round() as u32).clamp(1, max_height.max(1));

    let rgb = if (width, height) == (region.width, region.height) {
        rgb
    } else {
        resize_rgb(rgb, region.width, region.height, width, height)?
    };
    Ok(Screenshot {
        png: encode_png(&rgb, width, height)?,
        width,
        height,
    })
}

fn to_rgb(pixels: &[u32]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for pixel in pixels {
        let [b, g, r, _] = pixel.to_le_bytes();
        rgb.extend_from_slice(&[r, g, b]);
    }
    rgb
}

/// Blends the cursor with its hotspot at desktop position `x`, `y`.
fn draw_cursor(rgb: &mut [u8], region: Rect, image: &CursorImage, x: u32, y: u32) {
    let left = i64::from(x) - i64::from(image.hotspot_x) - i64::from(region.x);
    let top = i64::from(y) - i64::from(image.hotspot_y) - i64::from(region.y);
    for cy in 0..i64::from(image.height) {
        let ty = top + cy;
        if ty < 0 || ty >= i64::from(region.height) {
            continue;
        }
        for cx in 0..i64::from(image.width) {
            let tx = left + cx;
            if tx < 0 || tx >= i64::from(region.width) {
                continue;
            }
            let source = ((cy * i64::from(image.width) + cx) * 4) as usize;
            let Some(&[r, g, b, a]) = image
                .rgba
                .get(source..source + 4)
                .and_then(|s| <&[u8; 4]>::try_from(s).ok())
            else {
                continue;
            };
            if a == 0 {
                continue;
            }
            let target = ((ty * i64::from(region.width) + tx) * 3) as usize;
            let alpha = u32::from(a);
            for (channel, value) in rgb[target..target + 3].iter_mut().zip([r, g, b]) {
                *channel = ((u32::from(value) * alpha + u32::from(*channel) * (255 - alpha) + 127)
                    / 255) as u8;
            }
        }
    }
}

fn resize_rgb(
    rgb: Vec<u8>,
    width: u32,
    height: u32,
    new_width: u32,
    new_height: u32,
) -> Result<Vec<u8>, ScreenshotError> {
    let source = Image::from_vec_u8(width, height, rgb, PixelType::U8x3)
        .map_err(|e| ScreenshotError::Resize(e.to_string()))?;
    let mut target = Image::new(new_width, new_height, PixelType::U8x3);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new()
        .resize(&source, &mut target, &options)
        .map_err(|e| ScreenshotError::Resize(e.to_string()))?;
    Ok(target.into_vec())
}

fn encode_png(rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::with_capacity(rgb.len() / 4);
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(rgb)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_size_matches_the_documented_examples() {
        // Standard tier examples from the vision documentation.
        assert_eq!(model_size(1920, 1080, 1568, 1568), (1456, 819));
        assert_eq!(model_size(1075, 1520, 1568, 1568), (924, 1307));
        // High tier keeps common desktop sizes.
        assert_eq!(model_size(1920, 1080, 2576, 4784), (1920, 1080));
        assert_eq!(model_size(2560, 1440, 2576, 4784), (2560, 1440));
        let (w, h) = model_size(3840, 2160, 2576, 4784);
        assert!(w <= 2576 && w.div_ceil(28) * h.div_ceil(28) <= 4784);
    }

    #[test]
    fn limits_apply_the_box_and_the_tier() {
        let limits = ScreenshotLimits::default();
        assert_eq!(limits.fit(3840, 2160), (1920, 1080));
        assert_eq!(limits.fit(1366, 768), (1366, 768));
        assert_eq!(limits.fit(1080, 1920), (1080, 1920));
        let standard = ScreenshotLimits {
            tier: ImageTier::Standard,
            ..limits
        };
        assert_eq!(standard.fit(1920, 1080), (1456, 819));
    }

    #[test]
    fn coordinates_round_trip() {
        let space = ScreenshotSpace::new(3840, 2160, &ScreenshotLimits::default());
        assert_eq!((space.width, space.height), (1920, 1080));
        assert_eq!(space.to_desktop(0, 0), (0, 0));
        assert_eq!(space.to_desktop(1919, 1079), (3838, 2158));
        assert_eq!(space.to_desktop(100, 50), (200, 100));
        assert_eq!(space.to_desktop(-5, 99_999), (0, 2159));
        assert_eq!(space.from_desktop(201, 101), (100, 50));
        let same = ScreenshotSpace::new(1920, 1080, &ScreenshotLimits::default());
        assert_eq!(same.to_desktop(640, 480), (640, 480));
    }

    #[test]
    fn regions_map_to_desktop_rectangles() {
        let space = ScreenshotSpace::new(3840, 2160, &ScreenshotLimits::default());
        assert_eq!(
            space.region_to_desktop([10, 20, 19, 29]),
            Some(Rect::new(20, 40, 20, 20))
        );
        assert_eq!(
            space.region_to_desktop([19, 29, 10, 20]),
            Some(Rect::new(20, 40, 20, 20))
        );
        assert_eq!(space.region_to_desktop([5000, 5000, 6000, 6000]), None);
    }

    #[test]
    fn renders_scaled_png_with_cursor() {
        let mut fb = Framebuffer::default();
        fb.replace(vec![0x00FF_0000; 400 * 200], 400, 200);
        let cursor = CursorImage {
            width: 2,
            height: 2,
            hotspot_x: 0,
            hotspot_y: 0,
            rgba: vec![
                0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255,
            ],
        };
        let capture = Capture::take(&fb, None).unwrap();
        let shot = render(capture, Some((&cursor, 10, 10)), 200, 100, false).unwrap();
        assert_eq!((shot.width, shot.height), (200, 100));
        assert_eq!(&shot.png[1..4], b"PNG");
        let capture = Capture::take(&fb, Some(Rect::new(0, 0, 10, 10))).unwrap();
        let zoom = render(capture, None, 200, 100, true).unwrap();
        assert_eq!((zoom.width, zoom.height), (100, 100));
    }

    #[test]
    fn cursor_is_blended_at_its_hotspot() {
        let mut rgb = vec![0u8; 3 * 3 * 3];
        let cursor = CursorImage {
            width: 1,
            height: 1,
            hotspot_x: 0,
            hotspot_y: 0,
            rgba: vec![255, 255, 255, 255],
        };
        draw_cursor(&mut rgb, Rect::new(0, 0, 3, 3), &cursor, 1, 1);
        assert_eq!(&rgb[12..15], &[255, 255, 255]);
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
    }
}
