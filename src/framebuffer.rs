//! CPU copy of the remote desktop. The network side writes changed regions into it; the UI
//! uploads only those regions to the GPU, and the agent reads screenshots and change times
//! from it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// More separate dirty regions than this are uploaded as one full frame.
const MAX_DIRTY_RECTS: usize = 32;
/// How many recent updates are remembered for "what changed since frame N".
const HISTORY: usize = 256;
/// The server sends `0x00RRGGBB`; stored pixels get an opaque alpha so the GPU can show them
/// as they are.
const OPAQUE: u32 = 0xFF00_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn right(&self) -> u32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> u32 {
        self.y + self.height
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    /// Clips to a `width` × `height` area; `None` when nothing is left.
    pub fn clip(&self, width: u32, height: u32) -> Option<Rect> {
        let right = self.right().min(width);
        let bottom = self.bottom().min(height);
        (self.x < right && self.y < bottom)
            .then(|| Rect::new(self.x, self.y, right - self.x, bottom - self.y))
    }
}

/// Regions the GPU texture has to be refreshed from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GpuDirty {
    #[default]
    None,
    Full,
    Rects(Vec<Rect>),
}

#[derive(Debug)]
pub struct Framebuffer {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    frame: u64,
    last_change: Instant,
    gpu_dirty: GpuDirty,
    history: VecDeque<(u64, Rect)>,
}

impl Default for Framebuffer {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            frame: 0,
            last_change: Instant::now(),
            gpu_dirty: GpuDirty::None,
            history: VecDeque::new(),
        }
    }
}

impl Framebuffer {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixels as `0xFFRRGGBB` (opaque BGRA bytes in memory), row by row.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Number of updates applied so far.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn last_change(&self) -> Instant {
        self.last_change
    }

    fn resize(&mut self, width: u32, height: u32) {
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.pixels = vec![0; width as usize * height as usize];
            self.gpu_dirty = GpuDirty::Full;
            self.history.clear();
        }
    }

    /// Writes a tightly packed `region` of a `full_width` × `full_height` desktop.
    pub fn apply(&mut self, buffer: &[u32], full_width: u32, full_height: u32, region: Rect) {
        self.resize(full_width, full_height);
        let Some(clipped) = region.clip(full_width, full_height) else {
            return;
        };
        let source_stride = region.width as usize;
        if buffer.len() < source_stride * region.height as usize {
            return;
        }
        for row in 0..clipped.height as usize {
            let source = row * source_stride;
            let target = (clipped.y as usize + row) * full_width as usize + clipped.x as usize;
            for (out, pixel) in self.pixels[target..target + clipped.width as usize]
                .iter_mut()
                .zip(&buffer[source..source + clipped.width as usize])
            {
                *out = pixel | OPAQUE;
            }
        }
        self.changed(clipped);
    }

    /// Replaces the whole desktop.
    pub fn replace(&mut self, mut buffer: Vec<u32>, width: u32, height: u32) {
        if buffer.len() != width as usize * height as usize {
            return;
        }
        for pixel in &mut buffer {
            *pixel |= OPAQUE;
        }
        self.width = width;
        self.height = height;
        self.pixels = buffer;
        self.history.clear();
        self.gpu_dirty = GpuDirty::Full;
        self.changed(Rect::new(0, 0, width, height));
    }

    fn changed(&mut self, rect: Rect) {
        self.frame += 1;
        self.last_change = Instant::now();
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((self.frame, rect));
        let full_area = u64::from(self.width) * u64::from(self.height);
        self.gpu_dirty = match std::mem::take(&mut self.gpu_dirty) {
            GpuDirty::Full => GpuDirty::Full,
            GpuDirty::None => GpuDirty::Rects(vec![rect]),
            GpuDirty::Rects(mut rects) => {
                rects.push(rect);
                let area: u64 = rects.iter().map(Rect::area).sum();
                if rects.len() > MAX_DIRTY_RECTS || area * 2 > full_area {
                    GpuDirty::Full
                } else {
                    GpuDirty::Rects(rects)
                }
            }
        };
    }

    /// Takes the regions changed since the last call.
    pub fn take_gpu_dirty(&mut self) -> GpuDirty {
        std::mem::take(&mut self.gpu_dirty)
    }

    /// Marks everything for upload, for example after the window was hidden.
    pub fn invalidate_gpu(&mut self) {
        self.gpu_dirty = GpuDirty::Full;
    }

    /// Bounding box of everything that changed after `frame`, if anything did.
    pub fn changed_since(&self, frame: u64) -> Option<Rect> {
        if frame >= self.frame {
            return None;
        }
        let covered = self
            .history
            .front()
            .is_some_and(|(first, _)| *first <= frame + 1);
        if !covered {
            return Some(Rect::new(0, 0, self.width, self.height));
        }
        self.history
            .iter()
            .filter(|(number, _)| *number > frame)
            .map(|(_, rect)| *rect)
            .reduce(|a, b| a.union(&b))
    }

    /// Copies a region (clipped to the desktop) as tightly packed pixels.
    pub fn copy_region(&self, region: Rect) -> Option<(Vec<u32>, Rect)> {
        let clipped = region.clip(self.width, self.height)?;
        let mut out = Vec::with_capacity(clipped.area() as usize);
        for row in clipped.y..clipped.bottom() {
            let start = row as usize * self.width as usize + clipped.x as usize;
            out.extend_from_slice(&self.pixels[start..start + clipped.width as usize]);
        }
        Some((out, clipped))
    }
}

/// The framebuffer shared between the network task, the UI and the agent.
#[derive(Clone, Debug)]
pub struct SharedFramebuffer {
    inner: Arc<Mutex<Framebuffer>>,
    frames: Arc<watch::Sender<u64>>,
}

impl Default for SharedFramebuffer {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            frames: Arc::new(watch::channel(0).0),
        }
    }
}

impl SharedFramebuffer {
    pub fn lock(&self) -> MutexGuard<'_, Framebuffer> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Applies a change and wakes everyone waiting for frames.
    pub fn update(&self, change: impl FnOnce(&mut Framebuffer)) {
        let frame = {
            let mut framebuffer = self.lock();
            change(&mut framebuffer);
            framebuffer.frame()
        };
        self.frames.send_replace(frame);
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.frames.subscribe()
    }

    /// Waits until the screen has been quiet for `idle` since both the last update and `since`
    /// (the moment of the last action), but no longer than `max`. Returns whether it settled.
    pub async fn wait_settled(&self, since: Instant, idle: Duration, max: Duration) -> bool {
        let deadline = since.max(Instant::now()) + max;
        let mut frames = self.subscribe();
        loop {
            let quiet_since = self.lock().last_change().max(since);
            let now = Instant::now();
            let quiet_for = now.saturating_duration_since(quiet_since);
            if quiet_for >= idle {
                return true;
            }
            if now >= deadline {
                return false;
            }
            let wake = (quiet_since + idle).min(deadline);
            let _ =
                tokio::time::timeout(wake.saturating_duration_since(now), frames.changed()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framebuffer(width: u32, height: u32) -> Framebuffer {
        let mut framebuffer = Framebuffer::default();
        framebuffer.replace(vec![0; (width * height) as usize], width, height);
        framebuffer.take_gpu_dirty();
        framebuffer
    }

    #[test]
    fn apply_copies_the_region() {
        let mut fb = framebuffer(4, 3);
        fb.apply(&[1, 2, 3, 4], 4, 3, Rect::new(1, 1, 2, 2));
        let o = OPAQUE;
        assert_eq!(
            fb.pixels(),
            &[o, o, o, o, o, o | 1, o | 2, o, o, o | 3, o | 4, o]
        );
        assert_eq!(
            fb.take_gpu_dirty(),
            GpuDirty::Rects(vec![Rect::new(1, 1, 2, 2)])
        );
        assert_eq!(fb.take_gpu_dirty(), GpuDirty::None);
    }

    #[test]
    fn new_size_uploads_everything() {
        let mut fb = framebuffer(4, 3);
        fb.apply(&[7], 8, 8, Rect::new(0, 0, 1, 1));
        assert_eq!((fb.width(), fb.height()), (8, 8));
        assert_eq!(fb.take_gpu_dirty(), GpuDirty::Full);
    }

    #[test]
    fn many_or_large_rects_become_full() {
        let mut fb = framebuffer(100, 100);
        for i in 0..=MAX_DIRTY_RECTS as u32 {
            fb.apply(&[1], 100, 100, Rect::new(i, 0, 1, 1));
        }
        assert_eq!(fb.take_gpu_dirty(), GpuDirty::Full);
        fb.apply(&vec![1; 60 * 100], 100, 100, Rect::new(0, 0, 60, 100));
        fb.apply(&[1], 100, 100, Rect::new(99, 99, 1, 1));
        assert_eq!(fb.take_gpu_dirty(), GpuDirty::Full);
    }

    #[test]
    fn changed_since_unions_later_updates() {
        let mut fb = framebuffer(10, 10);
        let start = fb.frame();
        fb.apply(&[1], 10, 10, Rect::new(1, 1, 1, 1));
        fb.apply(&[1], 10, 10, Rect::new(5, 6, 1, 1));
        assert_eq!(fb.changed_since(start), Some(Rect::new(1, 1, 5, 6)));
        assert_eq!(fb.changed_since(fb.frame()), None);
    }

    #[test]
    fn copy_region_is_clipped() {
        let mut fb = framebuffer(3, 2);
        fb.apply(&[1, 2, 3, 4, 5, 6], 3, 2, Rect::new(0, 0, 3, 2));
        let (pixels, rect) = fb.copy_region(Rect::new(1, 0, 5, 5)).unwrap();
        assert_eq!(rect, Rect::new(1, 0, 2, 2));
        assert_eq!(pixels, vec![OPAQUE | 2, OPAQUE | 3, OPAQUE | 5, OPAQUE | 6]);
    }

    #[tokio::test]
    async fn waits_until_the_screen_is_quiet() {
        let shared = SharedFramebuffer::default();
        shared.update(|fb| fb.replace(vec![0; 4], 2, 2));
        let start = Instant::now();
        let writer = shared.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            writer.update(|fb| fb.apply(&[1], 2, 2, Rect::new(0, 0, 1, 1)));
        });
        assert!(
            shared
                .wait_settled(start, Duration::from_millis(80), Duration::from_secs(3))
                .await
        );
        // The update after 30 ms restarts the quiet period.
        assert!(start.elapsed() >= Duration::from_millis(110));
        let busy = Instant::now();
        assert!(
            !shared
                .wait_settled(busy, Duration::from_millis(200), Duration::from_millis(50))
                .await
        );
    }
}
