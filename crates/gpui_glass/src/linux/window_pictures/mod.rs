//! Other apps' windows as small pictures that follow them, for the window switcher: each through
//! an `ext-image-copy-capture` session of its own, on a connection and thread made for as long as
//! they are watched. The compositor answers a session only once its window has changed, so a still
//! window costs one copy. Sway 1.12, labwc, Hyprland and COSMIC offer it; KDE has a way of its own
//! ([`kwin`]).

mod kwin;
mod shrink;

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd};
use rustix::io::Errno;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_shm::{Format, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self as toplevel, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self as list, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1},
};

pub(crate) use self::shrink::shrink;
use crate::linux::capture::Buffer;
use crate::linux::{Error, capture::Image};

/// The least time between two pictures of one window: a video in a card needs no more.
const PACE: Duration = Duration::from_millis(66);

/// Windows, by what the compositor's pictures of them go by.
pub enum Names<T> {
    /// `ext_foreign_toplevel` identifiers.
    Toplevels(T),
    /// KWin's ids.
    KWin(T),
}

/// Watches windows until dropped.
pub struct Follower {
    stop: Arc<OwnedFd>,
}

impl Drop for Follower {
    fn drop(&mut self) {
        // Its thread leaves at the wake; were that lost, at the next picture nobody takes.
        rustix::io::write(&*self.stop, &1u64.to_ne_bytes()).ok();
    }
}

/// Send a picture of each window in `windows`, at most as large as `most`, now and each time it changes, until `send` says to stop or the
/// follower is dropped.
pub fn follow(
    windows: Names<Vec<String>>,
    most: (u32, u32),
    send: impl FnMut(&str, Image) -> bool + Send + 'static,
) -> Result<Follower, Error> {
    let failed = |why: &dyn std::fmt::Display| Error::Capture(format!("following windows: {why}"));
    let stop = Arc::new(eventfd(0, EventfdFlags::CLOEXEC).map_err(|why| failed(&why))?);
    let stopped = stop.clone();
    std::thread::Builder::new()
        .name("window-pictures".into())
        .spawn(move || match windows {
            Names::Toplevels(windows) => run(windows, most, send, &stopped),
            Names::KWin(windows) => kwin::run(windows, most, send, &stopped),
        })
        .map_err(|why| failed(&why))?;
    Ok(Follower { stop })
}

/// One window being watched. Its number is its events' user data.
struct Watched {
    name: String,
    session: ExtImageCopyCaptureSessionV1,
    source: ExtImageCaptureSourceV1,
    size: Option<(u32, u32)>,
    formats: Vec<Format>,
    /// Sent since the last frame began; the next one needs a buffer to them.
    fresh: bool,
    buffer: Option<(Buffer, Format, (u32, u32))>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    ready: bool,
    /// When the next frame may begin; `None` before the constraints are known, or for good.
    next: Option<Instant>,
}

#[derive(Default)]
struct State {
    /// The compositor's windows by identifier.
    known: HashMap<String, ExtForeignToplevelHandleV1>,
    watched: Vec<Watched>,
}

fn run(
    windows: Vec<String>,
    most: (u32, u32),
    mut send: impl FnMut(&str, Image) -> bool,
    stop: &OwnedFd,
) -> Option<()> {
    let connection = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
    let handle = queue.handle();
    let shm: WlShm = globals.bind(&handle, 1..=1, ()).ok()?;
    let _list: ExtForeignToplevelListV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
        globals.bind(&handle, 1..=1, ()).ok()?;
    let copies: ExtImageCopyCaptureManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let mut state = State::default();
    queue.roundtrip(&mut state).ok()?;
    for name in windows {
        let Some(window) = state.known.get(&name) else {
            continue;
        };
        let source = sources.create_source(window, &handle, ());
        let number = state.watched.len();
        state.watched.push(Watched {
            session: copies.create_session(&source, Options::empty(), &handle, number),
            name,
            source,
            size: None,
            formats: Vec::new(),
            fresh: false,
            buffer: None,
            frame: None,
            ready: false,
            next: None,
        });
    }
    loop {
        for (number, watched) in state.watched.iter_mut().enumerate() {
            if std::mem::take(&mut watched.ready)
                && let Some((buffer, format, size)) = &watched.buffer
            {
                let stride = u64::from(size.0) * 4;
                let read =
                    |row: u32, line: &mut [u8]| buffer.read_at(line, u64::from(row) * stride);
                if let Ok(image) = shrink(*format, *size, most, read)
                    && !send(&watched.name, image)
                {
                    return None;
                }
            }
            if watched.frame.is_none() && watched.next.is_some_and(|at| at <= Instant::now()) {
                watched.begin(&shm, &handle, number);
            }
        }
        let next = (state.watched.iter())
            .filter(|watched| watched.frame.is_none())
            .filter_map(|watched| watched.next)
            .min();
        wait(&mut queue, &mut state, stop, next)?;
    }
}

impl Watched {
    fn begin(&mut self, shm: &WlShm, handle: &QueueHandle<State>, number: usize) {
        let mut whole = false;
        if std::mem::take(&mut self.fresh) || self.buffer.is_none() {
            whole = true;
            self.buffer = (self.size.filter(|size| size.0 > 0 && size.1 > 0))
                .zip(shrink::choose(&self.formats))
                .and_then(|(size, format)| {
                    let shape = (size.0, size.1, size.0 * 4);
                    let buffer = Buffer::new(shm, format, shape, handle).ok()?;
                    Some((buffer, format, size))
                });
        }
        let Some((buffer, _, size)) = &self.buffer else {
            // No way to read this window as it is; new constraints may bring one.
            self.next = None;
            return;
        };
        let frame = self.session.create_frame(handle, number);
        frame.attach_buffer(&buffer.buffer);
        if whole {
            frame.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        }
        frame.capture();
        self.frame = Some(frame);
        self.next = Some(Instant::now() + PACE);
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

/// Dispatch what the compositor sends, for as long as nothing has come, until `next` at the
/// latest. `None` once told to stop, or when the connection is gone.
fn wait(
    queue: &mut EventQueue<State>,
    state: &mut State,
    stop: &OwnedFd,
    next: Option<Instant>,
) -> Option<()> {
    if queue.dispatch_pending(state).ok()? > 0 {
        return Some(());
    }
    match queue.flush() {
        Ok(()) => {}
        Err(WaylandError::Io(why)) if why.kind() == std::io::ErrorKind::WouldBlock => {}
        Err(_) => return None,
    }
    let Some(guard) = queue.prepare_read() else {
        return Some(());
    };
    let left = next.map(|at| at.saturating_duration_since(Instant::now()));
    let timeout = left.map(|left| Timespec {
        tv_sec: left.as_secs() as _,
        tv_nsec: left.subsec_nanos() as _,
    });
    let events = guard.connection_fd();
    let mut fds = [
        PollFd::new(&events, PollFlags::IN),
        PollFd::from_borrowed_fd(stop.as_fd(), PollFlags::IN),
    ];
    match rustix::event::poll(&mut fds, timeout.as_ref()) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(_) => return None,
    }
    if !fds[1].revents().is_empty() {
        return None;
    }
    if !fds[0].revents().is_empty() {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(why)) if why.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
    }
    queue.dispatch_pending(state).ok()?;
    Some(())
}

impl Dispatch<ExtImageCopyCaptureSessionV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: session::Event,
        number: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(watched) = state.watched.get_mut(*number) else {
            return;
        };
        match event {
            session::Event::BufferSize { width, height } => {
                // The first of a new set of constraints.
                watched.size = Some((width, height));
                watched.formats.clear();
            }
            session::Event::ShmFormat {
                format: WEnum::Value(format),
            } => watched.formats.push(format),
            session::Event::Done => {
                watched.fresh = true;
                watched.next.get_or_insert_with(Instant::now);
            }
            // The window closed.
            session::Event::Stopped => {
                watched.size = None;
                watched.formats.clear();
                watched.next = None;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, usize> for State {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: frame::Event,
        number: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(watched) = state.watched.get_mut(*number) else {
            return;
        };
        match event {
            frame::Event::Ready => watched.ready = true,
            frame::Event::Failed { reason } => match reason {
                // Resized since its constraints came: the new ones are on their way, or here.
                WEnum::Value(FailureReason::BufferConstraints) => watched.fresh = true,
                WEnum::Value(_) | WEnum::Unknown(_) => watched.next = None,
            },
            _ => return,
        }
        frame.destroy();
        watched.frame = None;
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        window: &ExtForeignToplevelHandleV1,
        event: toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let toplevel::Event::Identifier { identifier } = event {
            state.known.insert(identifier, window.clone());
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelListV1,
        _: list::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        list::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);
