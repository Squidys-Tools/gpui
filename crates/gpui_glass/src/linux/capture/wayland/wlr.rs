//! Reading one output with `wlr-screencopy-unstable-v1`, which every wlroots compositor (sway,
//! Hyprland, river, labwc, ...) has had for years.

use wayland_client::protocol::wl_shm::Format;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{
    self, Flags, ZwlrScreencopyFrameV1,
};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::{
    self, ZwlrScreencopyManagerV1,
};

use super::pixels::{choose, convert};
use super::shm::Buffer;
use super::{Connected, Outcome, State, wait};
use crate::linux::{Error, capture::Image};

/// The shared memory buffer the compositor wants, and how the frame ended.
#[derive(Default)]
pub(super) struct Shot {
    /// Format, width, height and stride.
    buffer: Option<(Format, u32, u32, u32)>,
    buffer_done: bool,
    y_invert: bool,
    pub(super) outcome: Option<Outcome>,
}

/// Read output number `index` whole, without its cursor.
pub(super) fn read(
    connected: &mut Connected,
    manager: &ZwlrScreencopyManagerV1,
    index: usize,
) -> Result<Image, Error> {
    let qh = connected.queue.handle();
    let output = connected
        .state
        .outputs
        .get(index)
        .and_then(|output| output.proxy.clone())
        .ok_or_else(|| Error::Capture("the output went away".into()))?;
    connected.state.wlr = Shot::default();
    let frame = manager.capture_output(0, &output, &qh, ());
    let result = capture(connected, manager, &frame, &qh);
    frame.destroy();
    result
}

fn capture(
    connected: &mut Connected,
    manager: &ZwlrScreencopyManagerV1,
    frame: &ZwlrScreencopyFrameV1,
    qh: &QueueHandle<State>,
) -> Result<Image, Error> {
    // Before version 3 there is no `buffer_done`: the one `buffer` event says all there is.
    let early = manager.version() < 3;
    wait(connected, |state| {
        state.wlr.outcome.is_some()
            || (state.wlr.buffer.is_some() && (early || state.wlr.buffer_done))
    })?;
    if let Some(Outcome::Failed(why)) = connected.state.wlr.outcome.take() {
        return Err(Error::Capture(why));
    }
    let (format, width, height, stride) =
        connected.state.wlr.buffer.ok_or_else(|| {
            Error::Capture("the compositor offered no shared memory buffer".into())
        })?;
    let shm = connected
        .shm
        .clone()
        .ok_or_else(|| Error::Capture("the compositor has no wl_shm".into()))?;
    let buffer = Buffer::new(&shm, format, (width, height, stride), qh)?;
    frame.copy(&buffer.buffer);
    wait(connected, |state| state.wlr.outcome.is_some())?;
    match connected.state.wlr.outcome.take() {
        Some(Outcome::Ready) => convert(
            format,
            &buffer.read()?,
            width,
            height,
            stride,
            connected.state.wlr.y_invert,
        ),
        Some(Outcome::Failed(why)) => Err(Error::Capture(why)),
        None => Err(Error::Capture("the capture ended without a result".into())),
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let shot = &mut state.wlr;
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(format) = format
                    && choose(&[format]).is_some()
                {
                    shot.buffer = Some((format, width, height, stride));
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => shot.buffer_done = true,
            zwlr_screencopy_frame_v1::Event::Flags { flags } => {
                shot.y_invert = match flags {
                    WEnum::Value(flags) => flags.contains(Flags::YInvert),
                    WEnum::Unknown(_) => false,
                };
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => shot.outcome = Some(Outcome::Ready),
            zwlr_screencopy_frame_v1::Event::Failed => {
                shot.outcome = Some(Outcome::Failed(
                    "the compositor could not copy the screen".into(),
                ));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrScreencopyManagerV1,
        _: zwlr_screencopy_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
