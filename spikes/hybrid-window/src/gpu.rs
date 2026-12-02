//! Drawing FabricUI frames with wgpu: to a window's surface, or to an image read back for GTK to show.

use fabric_ui::{Context, FrameOutput, Rect, Ui, Vec2, vec2};

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Gpu {
        let options = wgpu::RequestAdapterOptions { compatible_surface: surface, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("no GPU device");
        println!("GPU: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);
        Gpu { instance, adapter, device, queue }
    }
}

/// Runs one FabricUI frame filling `size` points.
pub fn frame(ctx: &mut Context, input: fabric_ui::UiInput, size: Vec2, f: impl FnOnce(&mut Ui)) -> FrameOutput {
    ctx.run(input, Rect::from_min_size(vec2(0.0, 0.0), size), f)
}

fn paint(gpu: &Gpu, renderer: &mut fabric_ui::UiRenderer, ctx: &mut Context, out: &FrameOutput, view: &wgpu::TextureView, target: [u32; 2]) -> wgpu::CommandEncoder {
    let ppp = ctx.pixels_per_point();
    renderer.prepare(&gpu.device, &gpu.queue, &mut ctx.fonts, out, target, ppp);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                depth_slice: None,
            })],
            ..Default::default()
        });
        renderer.paint(&mut pass, target);
    }
    encoder
}

/// A window's surface.
pub struct SurfaceTarget {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    renderer: fabric_ui::UiRenderer,
}

impl SurfaceTarget {
    pub fn new(gpu: &Gpu, surface: wgpu::Surface<'static>, width: u32, height: u32) -> SurfaceTarget {
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps.formats.iter().copied().find(|format| format.is_srgb()).unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gpu.device, &config);
        let renderer = fabric_ui::UiRenderer::new(&gpu.device, format);
        SurfaceTarget { surface, config, renderer }
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&gpu.device, &self.config);
    }

    pub fn present(&mut self, gpu: &Gpu, ctx: &mut Context, out: &FrameOutput) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            _ => {
                self.surface.configure(&gpu.device, &self.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let encoder = paint(gpu, &mut self.renderer, ctx, out, &view, [self.config.width, self.config.height]);
        gpu.queue.submit([encoder.finish()]);
        frame.present();
    }
}

/// (Linux only, for the GTK backend.) An image the frame is drawn into and read back from, as 32-bit BGRA rows (cairo's ARGB32 on little-endian
/// machines), for a toolkit that draws it itself.
#[cfg(target_os = "linux")]
pub struct ImageTarget {
    renderer: fabric_ui::UiRenderer,
    texture: Option<(wgpu::Texture, wgpu::Buffer, [u32; 2])>,
}

#[cfg(target_os = "linux")]
impl ImageTarget {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

    pub fn new(gpu: &Gpu) -> ImageTarget {
        ImageTarget { renderer: fabric_ui::UiRenderer::new(&gpu.device, Self::FORMAT), texture: None }
    }

    pub fn stride(width: u32) -> u32 {
        (width * 4).next_multiple_of(256)
    }

    /// Draws the frame at `size` pixels, and hands its rows (each `stride(width)` bytes) to `read`.
    pub fn draw(&mut self, gpu: &Gpu, ctx: &mut Context, out: &FrameOutput, size: [u32; 2], read: impl FnOnce(&[u8])) {
        let size = [size[0].max(1), size[1].max(1)];
        if self.texture.as_ref().is_none_or(|(_, _, at)| *at != size) {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: Self::FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (Self::stride(size[0]) * size[1]) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.texture = Some((texture, buffer, size));
        }
        let (texture, buffer, _) = self.texture.as_ref().unwrap();
        let view = texture.create_view(&Default::default());
        let mut encoder = paint(gpu, &mut self.renderer, ctx, out, &view, size);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(Self::stride(size[0])), rows_per_image: Some(size[1]) } },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        gpu.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU readback");
        {
            let data = buffer.slice(..).get_mapped_range();
            read(&data);
        }
        buffer.unmap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_fills_the_size_given() {
        let mut ctx = Context::new();
        let out = frame(&mut ctx, fabric_ui::UiInput::default(), vec2(200.0, 100.0), |ui| {
            assert_eq!(ui.max_rect().size(), vec2(200.0, 100.0));
            ui.label("drawn");
        });
        assert!(!out.quads.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn image_rows_are_padded_to_what_wgpu_copies() {
        assert_eq!(ImageTarget::stride(1), 256);
        assert_eq!(ImageTarget::stride(64), 256);
        assert_eq!(ImageTarget::stride(65), 512);
        assert_eq!(ImageTarget::stride(1000) % 256, 0);
    }
}
