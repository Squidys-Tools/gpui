//! Reading one output with `ext-image-copy-capture-v1`, the protocol compositors are converging
//! on (wlroots 0.19 and newer, COSMIC).

use wayland_client::protocol::wl_shm::Format;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    self, ExtImageCopyCaptureFrameV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    ExtImageCopyCaptureManagerV1, Options,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};

use super::pixels::{choose, convert};
use super::shm::Buffer;
use super::{Connected, Outcome, State, wait};
use crate::linux::{Error, capture::Image};

/// The session's constraints, as the compositor announces them, and how the frame ended.
#[derive(Default)]
pub(super) struct Shot {
    size: Option<(u32, u32)>,
    formats: Vec<Format>,
    constraints_done: bool,
    stopped: bool,
    pub(super) outcome: Option<Outcome>,
}

pub(super) struct Managers {
    pub(super) copy: ExtImageCopyCaptureManagerV1,
    pub(super) source: ExtOutputImageCaptureSourceManagerV1,
}

/// Read output number `index` whole, without its cursor.
pub(super) fn read(
    connected: &mut Connected,
    managers: &Managers,
    index: usize,
) -> Result<Image, Error> {
    let qh = connected.queue.handle();
    let output = connected
        .state
        .outputs
        .get(index)
        .and_then(|output| output.proxy.clone())
        .ok_or_else(|| Error::Capture("the output went away".into()))?;
    connected.state.ext = Shot::default();
    let source = managers.source.create_source(&output, &qh, ());
    let session = managers
        .copy
        .create_session(&source, Options::empty(), &qh, ());
    let result = capture(connected, &session, &qh);
    session.destroy();
    source.destroy();
    result
}

fn capture(
    connected: &mut Connected,
    session: &ExtImageCopyCaptureSessionV1,
    qh: &QueueHandle<State>,
) -> Result<Image, Error> {
    wait(connected, |state| {
        state.ext.constraints_done || state.ext.stopped
    })?;
    let shot = &connected.state.ext;
    if shot.stopped {
        return Err(Error::Capture("the compositor stopped the capture".into()));
    }
    let (width, height) = shot
        .size
        .ok_or_else(|| Error::Capture("the compositor gave no buffer size".into()))?;
    let format = choose(&shot.formats).ok_or_else(|| {
        Error::Capture(format!(
            "the compositor offers the screen only as {:?}, which is not read",
            shot.formats
        ))
    })?;
    let shm = connected
        .shm
        .clone()
        .ok_or_else(|| Error::Capture("the compositor has no wl_shm".into()))?;
    let stride = width * 4;
    let buffer = Buffer::new(&shm, format, (width, height, stride), qh)?;
    let frame = session.create_frame(qh, ());
    frame.attach_buffer(&buffer.buffer);
    frame.damage_buffer(0, 0, width as i32, height as i32);
    frame.capture();
    let waited = wait(connected, |state| state.ext.outcome.is_some());
    frame.destroy();
    waited?;
    match connected.state.ext.outcome.take() {
        Some(Outcome::Ready) => convert(format, &buffer.read()?, width, height, stride, false),
        Some(Outcome::Failed(why)) => Err(Error::Capture(why)),
        None => Err(Error::Capture("the capture ended without a result".into())),
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let shot = &mut state.ext;
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                shot.size = Some((width, height));
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(format),
            } => shot.formats.push(format),
            ext_image_copy_capture_session_v1::Event::Done => shot.constraints_done = true,
            ext_image_copy_capture_session_v1::Event::Stopped => shot.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => {
                state.ext.outcome = Some(Outcome::Ready);
            }
            ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
                state.ext.outcome = Some(Outcome::Failed(format!(
                    "the compositor could not copy the screen ({reason:?})"
                )));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtImageCaptureSourceV1,
        _: <ExtImageCaptureSourceV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
