//! breve: an event Windows signals when the device is lost, so an idle app needn't ask.

use anyhow::{Context, Result};
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Graphics::Direct3D11::{ID3D11Device, ID3D11Device4},
    System::Threading::CreateEventW,
};
use windows::core::Interface;

pub(crate) struct RemovedEvent {
    device: ID3D11Device4,
    event: HANDLE,
    cookie: u32,
}

// SAFETY: an event handle may be used from any thread, and it is closed only once, on drop.
unsafe impl Send for RemovedEvent {}

impl RemovedEvent {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let device: ID3D11Device4 = device.cast().context("no device removed event")?;
        let event = unsafe { CreateEventW(None, false, false, None) }
            .context("creating the device removed event")?;
        match unsafe { device.RegisterDeviceRemovedEvent(event) } {
            Ok(cookie) => Ok(Self {
                device,
                event,
                cookie,
            }),
            Err(error) => {
                unsafe { CloseHandle(event) }.log_err();
                Err(error).context("registering the device removed event")
            }
        }
    }

    pub(crate) fn handle(&self) -> HANDLE {
        self.event
    }
}

impl Drop for RemovedEvent {
    fn drop(&mut self) {
        unsafe {
            self.device.UnregisterDeviceRemoved(self.cookie);
            CloseHandle(self.event).log_err();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directx_devices::DirectXDevices;
    use windows::Win32::{Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject};

    #[test]
    fn a_working_device_signals_nothing() {
        let devices = DirectXDevices::new().unwrap();
        let removed = RemovedEvent::new(&devices.device).unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(removed.handle(), 0) },
            WAIT_TIMEOUT
        );
    }
}
