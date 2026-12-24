//! breve: draws `gpui::Glass`: the frame drawn so far is copied from under it and drawn back bent, as
//! through a lens.

use std::slice;

use anyhow::{Context, Result};
use gpui::{GlassDraw, GlassParams};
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
            params: create_constant_buffer::<GlassParams>(device)?,
            behind: Behind::new(device, 128, 64)?,
        })
    }

    /// Draw `glass` over what is in `frame`. Leaves the viewport on the glass.
    pub(super) fn draw(
        &mut self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        sampler: &Option<ID3D11SamplerState>,
        glass: &GlassDraw,
    ) -> Result<()> {
        let source = glass.source;
        if self.behind.width < source.width || self.behind.height < source.height {
            self.behind = Behind::new(
                device,
                source.width.max(self.behind.width),
                source.height.max(self.behind.height),
            )?;
        }
        let params = self.params.as_ref().context("glass params missing")?;
        update_buffer(device_context, params, &[glass.params])?;
        let from = D3D11_BOX {
            left: source.x,
            top: source.y,
            front: 0,
            right: source.x + source.width,
            bottom: source.y + source.height,
            back: 1,
        };
        let viewport = D3D11_VIEWPORT {
            TopLeftX: glass.visible.x as f32,
            TopLeftY: glass.visible.y as f32,
            Width: glass.visible.width as f32,
            Height: glass.visible.height as f32,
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
