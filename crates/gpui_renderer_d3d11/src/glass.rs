//! breve: a control's glass. A control asks for it with a quad no real one looks like (`Marker`), and
//! the frame drawn so far is copied from under it and drawn back bent, as through a lens. What a
//! marker holds is the same in gpui_renderer_wgpu/src/glass.rs.

use std::{ops::Range, slice};

use anyhow::{Context, Result};
use gpui::{Hsla, Quad, Rgba};
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
        ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
        ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
    },
    Dxgi::Common::DXGI_SAMPLE_DESC,
};

use super::{
    RENDER_TARGET_FORMAT, create_constant_buffer, create_depth_stencil_state,
    create_fragment_shader, create_opaque_blend_state, create_vertex_shader, set_pipeline_state,
    shader_resources::{ShaderModule, ShaderStage, shader_bytes},
    update_buffer,
};

/// A glass quad's `border_color`, on a quad with no border: `h` is this less the scale factor,
/// `s` how frosted it is, `l` how much it squeezes in what is around it and `a` its opacity.
const MARK: f32 = -100.0;

/// How far past the glass its quad reaches on every side, in logical pixels: room for its shadow,
/// and for what its edge shows from around it.
const HALO: f32 = 10.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
pub(super) struct Marker {
    params: Params,
    /// The part of the frame it copies.
    source: Area,
    /// The part it draws, with its content mask off.
    visible: Area,
}

pub(super) fn is_marker(quad: &Quad) -> bool {
    quad.border_color.h <= MARK
}

/// `range` of `quads` cut into runs of ordinary quads and single glass ones, in order.
pub(super) fn runs(quads: &[Quad], range: Range<usize>) -> Vec<Range<usize>> {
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
    pub(super) fn read(quad: &Quad, frame: [u32; 2]) -> Option<Self> {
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
pub(super) struct GlassPainter {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    blend_state: ID3D11BlendState,
    depth_stencil_state: ID3D11DepthStencilState,
    params: Option<ID3D11Buffer>,
    behind: Behind,
}

/// The part of the frame under a glass.
struct Behind {
    texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

impl Behind {
    fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: `desc` and `texture` outlive the call.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }?;
        let texture = texture.context("creating the copy behind the glass")?;
        let mut view = None;
        // SAFETY: `texture` is of this device and can be bound to a shader; `view` outlives the call.
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }?;
        Ok(Self {
            texture,
            view,
            width,
            height,
        })
    }
}

impl GlassPainter {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: create_vertex_shader(
                device,
                shader_bytes(ShaderModule::Glass, ShaderStage::Vertex)?,
            )?,
            fragment: create_fragment_shader(
                device,
                shader_bytes(ShaderModule::Glass, ShaderStage::Fragment)?,
            )?,
            blend_state: create_opaque_blend_state(device)?,
            depth_stencil_state: create_depth_stencil_state(device, D3D11_DEPTH_WRITE_MASK_ZERO)?,
            params: create_constant_buffer::<Params>(device)?,
            behind: Behind::new(device, 128, 64)?,
        })
    }

    /// Draw `marker`'s glass over what is in `frame`. Leaves the viewport on the glass.
    pub(super) fn draw(
        &mut self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        sampler: &Option<ID3D11SamplerState>,
        marker: &Marker,
    ) -> Result<()> {
        let source = marker.source;
        if self.behind.width < source.width || self.behind.height < source.height {
            self.behind = Behind::new(
                device,
                source.width.max(self.behind.width),
                source.height.max(self.behind.height),
            )?;
        }
        let params = self.params.as_ref().context("glass params missing")?;
        update_buffer(device_context, params, &[marker.params])?;
        let from = D3D11_BOX {
            left: source.x,
            top: source.y,
            front: 0,
            right: source.x + source.width,
            bottom: source.y + source.height,
            back: 1,
        };
        let viewport = D3D11_VIEWPORT {
            TopLeftX: marker.visible.x as f32,
            TopLeftY: marker.visible.y as f32,
            Width: marker.visible.width as f32,
            Height: marker.visible.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: both textures are of this device and one format, and `from` is inside the frame
        // and no larger than `behind`.
        unsafe {
            device_context.CopySubresourceRegion(
                &self.behind.texture,
                0,
                0,
                0,
                0,
                frame,
                0,
                Some(&from),
            );
            device_context.RSSetViewports(Some(slice::from_ref(&viewport)));
        }
        set_pipeline_state(
            device_context,
            &[None],
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
            &self.depth_stencil_state,
        );
        // SAFETY: everything bound is of this device, and `params` is laid out as the shader's.
        unsafe {
            device_context.PSSetConstantBuffers(2, Some(slice::from_ref(&self.params)));
            device_context.PSSetSamplers(0, Some(slice::from_ref(sampler)));
            device_context.PSSetShaderResources(0, Some(slice::from_ref(&self.behind.view)));
            device_context.Draw(3, 0);
            // A texture still bound to be read can't be copied to for the next glass.
            device_context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}
