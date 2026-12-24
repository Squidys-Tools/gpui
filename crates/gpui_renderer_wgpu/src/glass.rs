//! breve: a control's glass. A control asks for it with a quad no real one looks like (`Marker`), and
//! the frame drawn so far is copied from under it and drawn back bent, as through a lens.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use gpui::{Hsla, Quad, Rgba};

/// Slots of the uniform buffer; the largest offset alignment WebGPU allows.
const SLOT: u64 = 256;

/// A glass quad's `border_color`, on a quad with no border: `h` is this less the scale factor,
/// `s` how frosted it is, `l` how much it squeezes in what is around it and `a` its opacity.
const MARK: f32 = -100.0;

/// How far past the glass its quad reaches on every side, in logical pixels: room for its shadow,
/// and for what its edge shows from around it.
const HALO: f32 = 10.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Params {
    bounds: [f32; 4],
    source: [f32; 4],
    tint: [f32; 4],
    squeeze: f32,
    scale: f32,
    frost: f32,
    opacity: f32,
}

/// Where a glass may draw, in whole px of the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Marker {
    params: Params,
    /// The part of the frame it copies.
    source: Area,
    /// The part it draws, with its content mask off.
    visible: Area,
}

pub(crate) fn is_marker(quad: &Quad) -> bool {
    quad.border_color.h <= MARK
}

/// `range` of `quads` cut into runs of ordinary quads and single glass ones, in order.
pub(crate) fn runs(quads: &[Quad], range: Range<usize>) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for at in range {
        match runs.last_mut() {
            Some(run) if !is_marker(&quads[at]) && !is_marker(&quads[run.start]) => {
                run.end = at + 1;
            }
            _ => runs.push(at..at + 1),
        }
    }
    runs
}

fn area(left: f32, top: f32, right: f32, bottom: f32, frame: [u32; 2]) -> Option<Area> {
    let x = left.max(0.0) as u32;
    let y = top.max(0.0) as u32;
    let right = (right.max(0.0).ceil() as u32).min(frame[0]);
    let bottom = (bottom.max(0.0).ceil() as u32).min(frame[1]);
    (right > x && bottom > y).then(|| Area {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

impl Marker {
    /// The glass `quad` asks for in a `frame` this many px across, unless none of it shows.
    pub(crate) fn read(quad: &Quad, frame: [u32; 2]) -> Option<Self> {
        if !is_marker(quad) {
            return None;
        }
        let bounds = quad.bounds;
        let left = bounds.origin.x.as_f32();
        let top = bounds.origin.y.as_f32();
        let right = left + bounds.size.width.as_f32();
        let bottom = top + bounds.size.height.as_f32();
        let mask = quad.content_mask.bounds;
        let mask_left = mask.origin.x.as_f32();
        let mask_top = mask.origin.y.as_f32();
        let source = area(left, top, right, bottom, frame)?;
        let visible = area(
            left.max(mask_left),
            top.max(mask_top),
            right.min(mask_left + mask.size.width.as_f32()),
            bottom.min(mask_top + mask.size.height.as_f32()),
            frame,
        )?;
        let Hsla { h, s, l, a } = quad.border_color;
        let scale = MARK - h;
        let halo = HALO * scale;
        let tint = Rgba::from(quad.background.as_solid()?);
        // The tint was faded with its element as well as the glass, which fades it already.
        let tint_alpha = if a > 0.0 { tint.a / a } else { 0.0 };
        Some(Self {
            params: Params {
                bounds: [
                    left + halo,
                    top + halo,
                    right - left - 2.0 * halo,
                    bottom - top - 2.0 * halo,
                ],
                source: [
                    source.x as f32,
                    source.y as f32,
                    source.width as f32,
                    source.height as f32,
                ],
                tint: [tint.r, tint.g, tint.b, tint_alpha],
                squeeze: l,
                scale,
                frost: s,
                opacity: a,
            },
            source,
            visible,
        })
    }
}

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

    /// Have `slot` ready to draw `markers` on `frame`, from [`Self::draw`].
    pub(crate) fn prepare(
        slot: &mut Option<Self>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &wgpu::Texture,
        format: wgpu::TextureFormat,
        markers: &[Option<Marker>],
    ) {
        if slot
            .as_ref()
            .is_some_and(|made| made.format != format || made.copies != can_copy(frame))
        {
            *slot = None;
        }
        let painter = slot.get_or_insert_with(|| Self::new(device, frame, format));
        let widest = markers.iter().flatten().map(|marker| marker.source.width);
        let tallest = markers.iter().flatten().map(|marker| marker.source.height);
        let width = widest.max().unwrap_or(1);
        let height = tallest.max().unwrap_or(1);
        let small = painter.behind.width() < width || painter.behind.height() < height;
        let short = painter.params.size() < markers.len() as u64 * SLOT;
        if small {
            painter.behind = behind(
                device,
                painter.format,
                width.max(painter.behind.width()),
                height.max(painter.behind.height()),
            );
        }
        if short {
            painter.params = params(device, markers.len().next_power_of_two() as u64);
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
        for (at, marker) in markers.iter().enumerate() {
            if let Some(marker) = marker {
                queue.write_buffer(
                    &painter.params,
                    at as u64 * SLOT,
                    bytemuck::bytes_of(&marker.params),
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
        marker: &Marker,
    ) {
        if self.copies {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: marker.source.x,
                        y: marker.source.y,
                        z: 0,
                    },
                    ..frame.as_image_copy()
                },
                self.behind.as_image_copy(),
                wgpu::Extent3d {
                    width: marker.source.width,
                    height: marker.source.height,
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
        let Area {
            x,
            y,
            width,
            height,
        } = marker.visible;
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
                    size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                }),
            },
        ],
    })
}
