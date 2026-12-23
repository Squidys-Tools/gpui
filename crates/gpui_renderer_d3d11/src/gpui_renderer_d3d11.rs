#![cfg(target_os = "windows")]

mod directx_atlas;
mod directx_devices;
mod directx_renderer;
mod removed_event;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use anyhow::{Context, Result};
use gpui_util::ResultExt;
use windows::Win32::Foundation::{HANDLE, HWND};

use directx_devices::{DirectXDevices, try_to_recover_from_device_lost};
pub use directx_renderer::D3D11Renderer;
use removed_event::RemovedEvent;

/// Text rendering preferences used by the D3D11 glyph shaders.
#[derive(Clone, Copy)]
pub struct FontRenderingParams {
    pub gamma_ratios: [f32; 4],
    pub grayscale_enhanced_contrast: f32,
    pub subpixel_enhanced_contrast: f32,
    pub is_bgr: bool,
}

/// Shared D3D11 devices for windows in one graphics session.
#[derive(Clone)]
pub struct D3D11Session {
    devices: DirectXDevices,
    disable_direct_composition: bool,
    invalidate_devices: Arc<AtomicBool>,
}

impl D3D11Session {
    /// Creates the device set shared by the windows of a platform instance.
    pub fn new(disable_direct_composition: bool) -> Result<Self> {
        Ok(Self {
            devices: DirectXDevices::new().context("Creating DirectX devices")?,
            disable_direct_composition,
            invalidate_devices: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Whether windows need a DirectComposition presentation target.
    pub fn uses_direct_composition(&self) -> bool {
        !self.disable_direct_composition
    }

    /// Creates the renderer for a window with the platform's font preferences.
    pub fn create_renderer(
        &self,
        hwnd: HWND,
        font_params: FontRenderingParams,
    ) -> Result<D3D11Renderer> {
        D3D11Renderer::new(
            hwnd,
            &self.devices,
            self.disable_direct_composition,
            font_params,
            self.invalidate_devices.clone(),
        )
        .context("Creating DirectX renderer")
    }

    /// Rebuilds one window's resources using the recovered session's devices.
    pub fn recover_renderer(&self, renderer: &mut D3D11Renderer) -> Result<()> {
        renderer.handle_device_lost(&self.devices)
    }

    /// True for snapshots of the same session, including after device replacement.
    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.invalidate_devices, &other.invalidate_devices)
    }

    /// Returns a check for the frame thread. On device loss the callback receives
    /// the replacement session snapshot to install before drawing again.
    pub fn device_monitor(
        &self,
        on_recovered: impl Fn(&D3D11Session) + Send + 'static,
    ) -> DeviceMonitor {
        DeviceMonitor {
            removed: RemovedEvent::new(&self.devices.device).log_err(),
            graphics: self.clone(),
            on_recovered: Box::new(on_recovered),
        }
    }
}

/// breve: the release's check, with an event to wait on, so nothing polls while the app is idle.
pub struct DeviceMonitor {
    removed: Option<RemovedEvent>,
    graphics: D3D11Session,
    on_recovered: Box<dyn Fn(&D3D11Session) + Send>,
}

impl DeviceMonitor {
    /// Signalled when the device is lost. None where Windows can't tell.
    pub fn removed_event(&self) -> Option<HANDLE> {
        self.removed.as_ref().map(RemovedEvent::handle)
    }

    pub fn check(&mut self) -> Result<()> {
        let device_lost = unsafe { self.graphics.devices.device.GetDeviceRemovedReason() };
        if let Err(error) = device_lost {
            log::error!("DirectX device lost detected: {error:?}");
        } else if !self
            .graphics
            .invalidate_devices
            .swap(false, Ordering::Acquire)
        {
            return Ok(());
        }

        // Recreating the device too soon after loss can leave windows blank.
        std::thread::sleep(Duration::from_millis(350));
        self.graphics.devices = try_to_recover_from_device_lost(|| {
            DirectXDevices::new()
                .context("Failed to recreate new DirectX devices after device lost")
        })?;
        self.removed = RemovedEvent::new(&self.graphics.devices.device).log_err();
        log::info!("DirectX devices successfully recreated.");

        (self.on_recovered)(&self.graphics);
        Ok(())
    }
}
