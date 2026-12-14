//! The remote desktop as a GPU texture that egui draws. Only changed regions are uploaded, and
//! the bytes go up exactly as the server sent them.

use eframe::egui_wgpu::RenderState;
use egui::TextureId;

use crate::framebuffer::{GpuDirty, Rect, SharedFramebuffer};

/// The texture showing the remote desktop.
#[derive(Default)]
pub struct DesktopTexture {
    target: Option<Target>,
}

struct Target {
    texture: wgpu::Texture,
    id: TextureId,
    width: u32,
    height: u32,
    filter: wgpu::FilterMode,
}

impl DesktopTexture {
    /// Brings the texture up to date and returns it with its size in pixels. `filter` is
    /// `Nearest` when the desktop is shown 1:1 and `Linear` while it has to be scaled.
    pub fn sync(
        &mut self,
        render_state: &RenderState,
        framebuffer: &SharedFramebuffer,
        filter: wgpu::FilterMode,
    ) -> Option<(TextureId, u32, u32)> {
        let mut fb = framebuffer.lock();
        let (width, height) = (fb.width(), fb.height());
        if width == 0 || height == 0 {
            return None;
        }

        let reusable = self
            .target
            .as_ref()
            .is_some_and(|target| target.width == width && target.height == height);
        if !reusable {
            self.replace_texture(render_state, width, height, filter);
            fb.invalidate_gpu();
        } else if let Some(target) = self
            .target
            .as_mut()
            .filter(|target| target.filter != filter)
        {
            let view = target
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            render_state
                .renderer
                .write()
                .update_egui_texture_from_wgpu_texture(
                    &render_state.device,
                    &view,
                    filter,
                    target.id,
                );
            target.filter = filter;
        }
        let target = self.target.as_ref()?;

        let rects = match fb.take_gpu_dirty() {
            GpuDirty::None => Vec::new(),
            GpuDirty::Full => vec![Rect::new(0, 0, width, height)],
            GpuDirty::Rects(rects) => rects,
        };
        let bytes: &[u8] = bytemuck::cast_slice(fb.pixels());
        for rect in rects.iter().filter_map(|rect| rect.clip(width, height)) {
            render_state.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &target.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: rect.x,
                        y: rect.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: (u64::from(rect.y) * u64::from(width) + u64::from(rect.x)) * 4,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(rect.height),
                },
                wgpu::Extent3d {
                    width: rect.width,
                    height: rect.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        Some((target.id, width, height))
    }

    fn replace_texture(
        &mut self,
        render_state: &RenderState,
        width: u32,
        height: u32,
        filter: wgpu::FilterMode,
    ) {
        let texture = render_state
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("remote desktop"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // The framebuffer holds 0xFFRRGGBB, which is B, G, R, A in memory. egui expects
                // gamma-encoded values in a non-sRGB texture, which is what the server sends.
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut renderer = render_state.renderer.write();
        let id = match self.target.take() {
            Some(old) => {
                renderer.update_egui_texture_from_wgpu_texture(
                    &render_state.device,
                    &view,
                    filter,
                    old.id,
                );
                old.texture.destroy();
                old.id
            }
            None => renderer.register_native_texture(&render_state.device, &view, filter),
        };
        self.target = Some(Target {
            texture,
            id,
            width,
            height,
            filter,
        });
    }

    /// Releases the texture.
    pub fn free(&mut self, render_state: &RenderState) {
        if let Some(target) = self.target.take() {
            render_state.renderer.write().free_texture(&target.id);
        }
    }
}
