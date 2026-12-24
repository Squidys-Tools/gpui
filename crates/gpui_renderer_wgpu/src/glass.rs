//! breve: draws `gpui::Glass`: the frame drawn so far is copied from under it and drawn back bent, as
//! through a lens.

use gpui::{GlassArea, GlassDraw, GlassParams};

/// Slots of the uniform buffer: room for the params, at the largest offset alignment WebGPU allows.
const SLOT: u64 = (size_of::<GlassParams>() as u64).next_multiple_of(256);

/// Draws glass. Made for the first frame that has any.
pub(crate) struct GlassPainter {
    format: wgpu::TextureFormat,
    copies: bool,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    behind: wgpu::Texture,
    params: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl GlassPainter {
    /// A painter for `frame`, drawn through a view of `format`: an sRGB surface has a plain view,
    /// and the copy is read the same way. A frame that can't be copied from (some GL surfaces)
    /// gets glass with nothing in it: the tint and the rim, blended over what is there.
    fn new(device: &wgpu::Device, frame: &wgpu::Texture, format: wgpu::TextureFormat) -> Self {
        let copies = can_copy(frame);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("control_glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("glass.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("control_glass"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("control_glass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("control_glass"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_glass"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_glass"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: (!copies).then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("control_glass"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let behind = behind(device, format, 128, 64);
        let params = params(device, 8);
        let bind_group = bind(device, &layout, &behind, &sampler, &params);
        Self {
            format,
            copies,
            layout,
            pipeline,
            sampler,
            behind,
            params,
            bind_group,
        }
    }

    /// Have `slot` ready to draw `glasses` on `frame`, from [`Self::draw`].
    pub(crate) fn prepare(
        slot: &mut Option<Self>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &wgpu::Texture,
        format: wgpu::TextureFormat,
        glasses: &[Option<GlassDraw>],
    ) {
        if slot
            .as_ref()
            .is_some_and(|made| made.format != format || made.copies != can_copy(frame))
        {
            *slot = None;
        }
        let painter = slot.get_or_insert_with(|| Self::new(device, frame, format));
        let widest = glasses.iter().flatten().map(|glass| glass.source.width);
        let tallest = glasses.iter().flatten().map(|glass| glass.source.height);
        let width = widest.max().unwrap_or(1);
        let height = tallest.max().unwrap_or(1);
        let small = painter.behind.width() < width || painter.behind.height() < height;
        let short = painter.params.size() < glasses.len() as u64 * SLOT;
        if small {
            painter.behind = behind(
                device,
                painter.format,
                width.max(painter.behind.width()),
                height.max(painter.behind.height()),
            );
        }
        if short {
            painter.params = params(device, glasses.len().next_power_of_two() as u64);
        }
        if small || short {
            painter.bind_group = bind(
                device,
                &painter.layout,
                &painter.behind,
                &painter.sampler,
                &painter.params,
            );
        }
        for (at, glass) in glasses.iter().enumerate() {
            if let Some(glass) = glass {
                queue.write_buffer(
                    &painter.params,
                    at as u64 * SLOT,
                    bytemuck::cast_slice(&glass.params),
                );
            }
        }
    }

    /// Draw the glass prepared at `slot`, over what `encoder` has drawn into `frame`.
    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
        view: &wgpu::TextureView,
        slot: usize,
        glass: &GlassDraw,
    ) {
        if self.copies {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: glass.source.x,
                        y: glass.source.y,
                        z: 0,
                    },
                    ..frame.as_image_copy()
                },
                self.behind.as_image_copy(),
                wgpu::Extent3d {
                    width: glass.source.width,
                    height: glass.source.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("control_glass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        });
        let GlassArea {
            x,
            y,
            width,
            height,
        } = glass.visible;
        pass.set_scissor_rect(x, y, width, height);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[slot as u32 * SLOT as u32]);
        pass.draw(0..3, 0..1);
    }
}

fn can_copy(frame: &wgpu::Texture) -> bool {
    frame.usage().contains(wgpu::TextureUsages::COPY_SRC)
}

fn behind(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("behind_control_glass"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn params(device: &wgpu::Device, slots: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("control_glass"),
        size: slots * SLOT,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    behind: &wgpu::Texture,
    sampler: &wgpu::Sampler,
    params: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let view = behind.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("control_glass"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: params,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<GlassParams>() as u64),
                }),
            },
        ],
    })
}
