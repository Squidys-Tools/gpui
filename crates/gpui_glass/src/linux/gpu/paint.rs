//! Drawing the lens: the pipeline, the parameters the shader takes, and a surface to draw on.

use crate::petals::Packed;
use crate::{Finish, Outline};
use bytemuck::{Pod, Zeroable};

use super::{BEVEL, FORMAT, Gpu, Source, failed};
use crate::linux::Error;

impl Outline {
    fn edges(self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height]
    }
}

/// Where the lens window is, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// The window's top-left inside the reading it is drawn over.
    pub origin: (i32, i32),
    pub size: (u32, u32),
    pub scale: f32,
    pub outline: Outline,
    /// The blur's standard deviation, logical pixels.
    pub blur: f32,
    /// Clear glass as the capsule's, not the soft bevel.
    pub panel: bool,
    /// The capsule, and its own blur; none has no height.
    pub capsule: Outline,
    pub capsule_blur: f32,
    /// The drop of glass held over the capsule, and how far it has melted from solid (0) to
    /// glass (1); none has no height.
    pub drop: Outline,
    pub melted: f32,
    /// What a panel is cut to, in place of the whole of it.
    pub cut: Option<Packed>,
    pub finish: Finish,
}

/// `Params` in lens.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    source_size: [f32; 2],
    origin: [f32; 2],
    outline: [f32; 4],
    radius: f32,
    scale: f32,
    bevel: f32,
    bending: f32,
    blur: f32,
    fringe: f32,
    capsule_blur: f32,
    melted: f32,
    capsule: [f32; 4],
    drop: [f32; 4],
    finish: [f32; 4],
    petals: Packed,
}

pub(super) fn lens_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("glass lens"),
        entries: &[
            entry(
                0,
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                1,
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            entry(
                2,
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
        ],
    })
}

/// A full-screen-triangle pipeline for `shader` (entry points `vs` and `fs`) into `format`, with
/// premultiplied alpha blending off: the shader writes the final colour. `layout` of `None` lets
/// wgpu derive it from the shader.
pub(super) fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: Option<&wgpu::BindGroupLayout>,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::RenderPipeline {
    let pipeline_layout = layout.map(|layout| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        })
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: pipeline_layout.as_ref(),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl Gpu {
    /// Record the lens over `source` into `target`, whose pixels are the window's.
    pub(super) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        target: &wgpu::TextureView,
        source: &Source,
        placed: Placed,
    ) -> Result<(), Error> {
        let Outline {
            x,
            y,
            width,
            height,
            radius,
        } = placed.outline;
        let finish = placed.finish.limited();
        let params = Params {
            source_size: [source.size.0 as f32, source.size.1 as f32],
            origin: [placed.origin.0 as f32, placed.origin.1 as f32],
            outline: [x, y, width, height],
            radius,
            scale: placed.scale,
            bevel: if placed.panel { 0.0 } else { BEVEL },
            bending: finish.bend,
            blur: placed.blur * placed.scale,
            fringe: finish.fringe,
            capsule_blur: placed.capsule_blur * placed.scale,
            melted: placed.melted,
            capsule: placed.capsule.edges(),
            drop: placed.drop.edges(),
            finish: [finish.light, finish.shade, finish.color, 0.0],
            petals: placed.cut.unwrap_or(Packed::zeroed()),
        };
        // One per draw: a lens window drawing while another is, on the one queue, can't share it.
        let uniforms = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass params"),
            size: size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        let mut mapped = uniforms
            .slice(..)
            .get_mapped_range_mut()
            .map_err(|why| failed("params", why))?;
        mapped.copy_from_slice(bytemuck::bytes_of(&params));
        drop(mapped);
        uniforms.unmap();
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass lens"),
            layout: &self.lens_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("glass lens"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

/// One lens window's surface, drawn with the shared [`Gpu`].
pub struct Painter {
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    pipeline: wgpu::RenderPipeline,
    config: wgpu::SurfaceConfiguration,
}

impl Painter {
    /// Draw on `target`: a window or a Wayland subsurface, as raw handles (`Arc` of anything with
    /// `raw-window-handle`'s window and display handles, or a `wgpu::SurfaceTarget` of your own).
    pub fn new(gpu: &Gpu, target: impl Into<wgpu::SurfaceTarget<'static>>) -> Result<Self, Error> {
        let surface = gpu
            .instance
            .create_surface(target)
            .map_err(|why| failed("surface", why))?;
        let capabilities = surface.get_capabilities(&gpu.adapter);
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| capabilities.formats.contains(format))
        .ok_or_else(|| failed("surface", "no non-sRGB 8-bit format"))?;
        // The lens is translucent at its edge and shows the desktop through it.
        if !capabilities
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err(failed("surface", "no premultiplied alpha"));
        }
        // The window it is under sets the pace. Waiting for a frame of its own would hang: on a
        // synchronised subsurface one shows only once the window's next does.
        let present_mode = [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate]
            .into_iter()
            .find(|mode| capabilities.present_modes.contains(mode))
            .unwrap_or(wgpu::PresentMode::Fifo);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: 1,
            height: 1,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            color_space: wgpu::SurfaceColorSpace::default(),
            view_formats: vec![],
        };
        surface.configure(&gpu.device, &config);
        // Compiled already for the format nearly every surface has: a window opens without the wait.
        let pipeline = if format == FORMAT {
            gpu.image_pipeline.clone()
        } else {
            pipeline(
                &gpu.device,
                &gpu.lens_shader,
                Some(&gpu.lens_layout),
                format,
                "glass lens",
            )
        };
        Ok(Self {
            gpu: gpu.clone(),
            surface,
            pipeline,
            config,
        })
    }

    /// Draw the lens for a window at `placed`. The surface only grows: the window clips what lies
    /// past its edge, and resizing buffers on every frame of a spring would cost more
    /// than drawing a few spare pixels. False if it can't be drawn on right now (hidden, or out of
    /// time).
    pub fn draw(&mut self, source: &Source, placed: Placed) -> Result<bool, Error> {
        let grown = |now: u32, wanted: u32| now.max(wanted).max(1);
        let width = grown(self.config.width, placed.size.0);
        let height = grown(self.config.height, placed.size.1);
        if (width, height) != (self.config.width, self.config.height) {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.gpu.device, &self.config);
        }
        let mut next = self.surface.get_current_texture();
        if let wgpu::CurrentSurfaceTexture::Outdated = next {
            self.surface.configure(&self.gpu.device, &self.config);
            next = self.surface.get_current_texture();
        }
        let frame = match next {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Outdated => return Ok(false),
            wgpu::CurrentSurfaceTexture::Lost => return Err(failed("surface", "lost")),
            wgpu::CurrentSurfaceTexture::Validation => return Err(failed("surface", "invalid")),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.gpu
            .draw(&mut encoder, &self.pipeline, &view, source, placed)?;
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(frame);
        Ok(true)
    }
}
