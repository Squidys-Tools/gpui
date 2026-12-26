//! Following the screen: a live lens's capture, the rate it runs at and the frames it brings.

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, D3D11_TEXTURE2D_DESC};
use windows::core::Error;

use super::State;
use super::capture::Mirror;
use crate::pace::Pace;
use gpui_util::ResultExt as _;

/// How often a live lens follows a screen that is changing.
const LIVE_FPS: u32 = 30;
/// How often it follows one that has held still: enough to catch it moving again.
const STILL_FPS: u32 = 10;

impl State {
    pub(super) fn fps(&self) -> u32 {
        if self.pace.is_still() {
            STILL_FPS
        } else {
            LIVE_FPS
        }
    }

    pub(super) fn start_live(&mut self) -> windows::core::Result<()> {
        let (Some(shared), Some(source)) = (&self.shared, &self.source) else {
            return Err(Error::new(
                E_FAIL,
                "live glass needs the live compositor glass",
            ));
        };
        let mirror = match self.mirror.take() {
            Some(mirror) => mirror,
            None => Mirror::new(shared)?,
        };
        self.pace = Pace::default();
        let fps = self.fps();
        let device = &self.painter.gpu.capture_device;
        let capture = mirror.capture(
            source.rect,
            [self.owner, self.window],
            device,
            self.frames.clone(),
            fps,
        );
        self.mirror = Some(mirror);
        self.capture = Some(capture?);
        self.aimed = Some(source.rect);
        Ok(())
    }

    /// Start the capture a floating lens asked for, if it is still showing. False if it was
    /// refused.
    pub(super) fn start_pending(&mut self) -> bool {
        if !std::mem::take(&mut self.start_pending) || self.placed.is_none() {
            return true;
        }
        let started = self.start_live();
        if let Err(e) = &started {
            log::info!("floating lens can't follow the screen ({e})");
        }
        started.is_ok()
    }

    /// Wake the lens's task.
    pub(super) fn wake(&self) {
        match self.frames.try_send(()) {
            // Full: it is already woken.
            Ok(()) | Err(async_channel::TrySendError::Full(())) => {}
            Err(async_channel::TrySendError::Closed(())) => log::info!("lens task ended"),
        }
    }

    pub(super) fn stop_live(&mut self) {
        self.aimed = None;
        self.start_pending = false;
        if self.capture.take().is_some()
            && let Some(mirror) = &self.mirror
        {
            mirror.hide();
        }
    }

    /// The live copy has a new frame: copy it in and redraw.
    pub(super) fn follow_screen(&mut self) {
        let (Some(capture), Some(placed), Some(source)) =
            (&self.capture, self.placed, &mut self.source)
        else {
            return;
        };
        let gpu = &self.painter.gpu;
        let (pace, mut changed, mut repace) = (&mut self.pace, false, false);
        let wanted = |dirty| {
            let step = pace.frame(dirty);
            repace = step.repace;
            step.draw
        };
        let read = capture.newest(wanted, |frame| {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { frame.GetDesc(&mut desc) };
            let from = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: desc
                    .Width
                    .min((source.rect.right - source.rect.left) as u32),
                bottom: desc
                    .Height
                    .min((source.rect.bottom - source.rect.top) as u32),
                back: 1,
            };
            unsafe {
                gpu.context.CopySubresourceRegion(
                    &source.texture,
                    0,
                    0,
                    0,
                    0,
                    frame,
                    0,
                    Some(&from),
                );
            }
            gpu.filled(source);
            changed = true;
        });
        read.log_err();
        if changed {
            if let Some(aimed) = self.aimed {
                source.rect = aimed;
            }
            self.painter.draw(source, placed).log_err();
        }
        if repace && let Some(capture) = &self.capture {
            capture.pace(self.fps());
        }
    }
}
