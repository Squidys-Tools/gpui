//! The device and the shader, made once (the compile is most of a lens's startup cost) and shared
//! by every lens window, and the screen reading as a mipmapped texture: its mips are the blur.

mod paint;

use std::sync::mpsc;

use crate::linux::Error;
use crate::linux::capture::Image;

pub use self::paint::{Painter, Placed};

/// The soft round bevel: how far in from the edge it curves and how far the very edge bends
/// what is behind it, both in logical pixels (the Windows lens's values).
const BEVEL: f32 = 36.0;
const STRENGTH: f32 = 34.0;
/// The colour split at the edge, as a share of the bend.
const DISPERSION: f32 = 0.08;
/// Mip levels of the screen read: enough for the blur's level and the taps around it.
const MIPS: u32 = 6;
/// The format of readings and of what the lens draws; not sRGB, as on Windows, so colours pass
/// through as they were read.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

fn failed(what: &str, why: impl std::fmt::Display) -> Error {
    Error::Gpu(format!("{what}: {why}"))
}

/// The screen read, on the GPU. Its size is the reading's.
pub struct Source {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl Source {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// A wgpu device with the lens's pipelines. Cheap to clone: a handle to share.
#[derive(Clone)]
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    sampler: wgpu::Sampler,
    mips: wgpu::RenderPipeline,
    lens_layout: wgpu::BindGroupLayout,
    lens_shader: wgpu::ShaderModule,
    /// For a target of [`FORMAT`]: [`Gpu::render`]'s, and most surfaces.
    image_pipeline: wgpu::RenderPipeline,
}

impl Gpu {
    /// Open the GPU with Vulkan: the integrated one if there are two, as an always-on app
    /// shouldn't wake the discrete GPU. Software Vulkan (llvmpipe) counts, which is how the tests
    /// run.
    pub fn new() -> Result<Self, Error> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|why| failed("no Vulkan adapter", why))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gpui glass"),
            // The default reserves video memory in blocks of 128 MB; a lens needs a few.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|why| failed("Vulkan device", why))?;
        Self::with(instance, adapter, device, queue)
    }

    fn with(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, Error> {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let lens_shader =
            device.create_shader_module(wgpu::include_wgsl!("../../shaders/lens.wgsl"));
        let mips_shader =
            device.create_shader_module(wgpu::include_wgsl!("../../shaders/mips.wgsl"));
        let mips = paint::pipeline(&device, &mips_shader, None, FORMAT, "glass mips");
        let lens_layout = paint::lens_layout(&device);
        let image_pipeline = paint::pipeline(
            &device,
            &lens_shader,
            Some(&lens_layout),
            FORMAT,
            "glass lens",
        );
        if let Some(why) = pollster::block_on(scope.pop()) {
            return Err(failed("lens shader", why));
        }
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            sampler,
            mips,
            lens_layout,
            lens_shader,
            image_pipeline,
        })
    }

    /// Put `image` on the GPU, its mips filled.
    pub fn source(&self, image: &Image) -> Result<Source, Error> {
        let (width, height) = (image.width, image.height);
        if width == 0 || height == 0 || image.bgra.len() != width as usize * height as usize * 4 {
            return Err(failed("reading", "its size and its pixels disagree"));
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(failed("reading", "larger than the GPU takes"));
        }
        // wgpu frees the last reading only when polled; its room is this one's.
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|why| failed("reading", why))?;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glass source"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: MIPS.min(width.max(height).ilog2() + 1),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            texture_binding_view_dimension: None,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            &image.bgra,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let source = Source {
            texture,
            view,
            size: (width, height),
        };
        self.fill_mips(&source);
        Ok(source)
    }

    /// `source`'s top level has changed: blur it down its mips.
    fn fill_mips(&self, source: &Source) {
        let levels = source.texture.mip_level_count();
        let layout = self.mips.get_bind_group_layout(0);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for level in 1..levels {
            let level_view = |mip: u32| {
                source.texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            };
            let above = level_view(level - 1);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass mips"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&above),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let target = level_view(level);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass mips"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.mips);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Draw the lens for a window at `placed` over `source` into an image of the window's size:
    /// premultiplied BGRA, transparent outside the shape. The offscreen twin of [`Painter`],
    /// which the tests and the capture example use.
    pub fn render(&self, source: &Source, placed: Placed) -> Result<Image, Error> {
        let (width, height) = (placed.size.0.max(1), placed.size.1.max(1));
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glass render"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            texture_binding_view_dimension: None,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw(&mut encoder, &self.image_pipeline, &view, source, placed)?;
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass readback"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let (done, mapped) = mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                done.send(result).ok();
            });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|why| failed("readback", why))?;
        mapped
            .recv()
            .map_err(|why| failed("readback", why))?
            .map_err(|why| failed("readback", why))?;
        let data = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|why| failed("readback", why))?;
        let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
        for rows in data.chunks_exact(row as usize) {
            bgra.extend_from_slice(&rows[..width as usize * 4]);
        }
        drop(data);
        readback.unmap();
        Ok(Image {
            width,
            height,
            bgra,
        })
    }
}
