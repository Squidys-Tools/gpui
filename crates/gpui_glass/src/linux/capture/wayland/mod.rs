//! Reading the screen on Wayland, once: a connection of its own per read, nothing kept.
//!
//! Compositors that hand a client the screen do it with `ext-image-copy-capture-v1` (wlroots 0.19,
//! COSMIC) or the older `wlr-screencopy-unstable-v1` (every wlroots compositor), and KWin over
//! D-Bus. GNOME's Mutter offers none without a portal prompt, so there [`supported`] says no and the
//! window keeps a tinted fill. The desktop rectangle asked for is read from every output it
//! overlaps, each without its cursor and whole but on KWin, and laid together (see [`outputs`] for how
//! outputs of different scales map onto physical desktop pixels).

mod ext;
mod kwin;
mod outputs;
mod pixels;
mod shm;
mod wlr;

use std::time::{Duration, Instant};

use crate::Rect;
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::{self, WlShmPool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::{
    self, ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    self, ExtImageCopyCaptureManagerV1,
};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::{
    self, ZxdgOutputManagerV1,
};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

use self::outputs::Output;
use self::pixels::Canvas;
pub(crate) use self::shm::Buffer;
use super::{Display, Image};
use crate::linux::Error;
use crate::linux::kwin::KWin;

/// How long one read may take in all. It takes a few milliseconds; this is for a compositor that
/// stops answering.
const TIMEOUT: Duration = Duration::from_secs(3);

/// How a frame ended.
pub(super) enum Outcome {
    Ready,
    Failed(String),
}

/// What events fill in while a read waits.
#[derive(Default)]
pub(super) struct State {
    outputs: Vec<Output>,
    synced: bool,
    ext: ext::Shot,
    wlr: wlr::Shot,
}

struct Connected {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    globals: GlobalList,
    shm: Option<WlShm>,
    deadline: Instant,
}

/// The compositor's way to copy the screen.
enum Protocol {
    Ext,
    Wlr,
    KWin(KWin),
}

/// Which protocol to read with, given whether the compositor advertises an interface.
fn protocol(advertises: impl Fn(&str) -> bool) -> Result<Protocol, Error> {
    if !advertises("wl_shm") || !advertises("wl_output") {
        return Err(Error::Unsupported(
            "the compositor has no wl_shm or wl_output".into(),
        ));
    }
    if advertises("ext_image_copy_capture_manager_v1")
        && advertises("ext_output_image_capture_source_manager_v1")
    {
        Ok(Protocol::Ext)
    } else if advertises("zwlr_screencopy_manager_v1") {
        Ok(Protocol::Wlr)
    } else {
        Err(Error::Unsupported(
            "the compositor offers neither ext-image-copy-capture nor wlr-screencopy \
             (GNOME's Mutter offers neither)"
                .into(),
        ))
    }
}

/// Which protocol `connected`'s compositor has, or KWin's own way.
fn way(connected: &Connected) -> Result<Protocol, Error> {
    protocol(advertised(&connected.globals)).or_else(|why| match (why, KWin::connect()) {
        (_, Ok(kwin)) => Ok(Protocol::KWin(kwin)),
        (Error::Unsupported(why), Err(kwin)) => Err(Error::Unsupported(format!("{why}; {kwin}"))),
        (why, Err(_)) => Err(why),
    })
}

fn connect() -> Result<Connected, Error> {
    let connection = Connection::connect_to_env()
        .map_err(|e| Error::Unsupported(format!("no Wayland connection: {e}")))?;
    let (globals, queue) = registry_queue_init::<State>(&connection)
        .map_err(|e| Error::Capture(format!("reading the Wayland globals: {e}")))?;
    Ok(Connected {
        connection,
        queue,
        state: State::default(),
        globals,
        shm: None,
        deadline: Instant::now() + TIMEOUT,
    })
}

fn advertised(globals: &GlobalList) -> impl Fn(&str) -> bool {
    let interfaces: Vec<String> = globals
        .contents()
        .with_list(|list| list.iter().map(|global| global.interface.clone()).collect());
    move |interface| interfaces.iter().any(|name| name == interface)
}

/// Whether this session can be read, and if not, why.
pub(super) fn supported() -> Result<(), Error> {
    way(&connect()?).map(|_| ())
}

/// Every output with a name and a mode.
pub(super) fn displays() -> Result<Vec<Display>, Error> {
    let mut connected = connect()?;
    let qh = connected.queue.handle();
    bind_outputs(&mut connected, &qh);
    sync(&mut connected)?;
    let displays = connected.state.outputs.iter().filter_map(|output| {
        Some(Display {
            name: output.name.clone()?,
            area: output.desktop_rect()?,
            scale: output.ratio()?,
        })
    });
    Ok(displays.collect())
}

/// Read `rect`, in physical desktop pixels, from the outputs it overlaps. Where it overlaps
/// none, or an output refuses, it is an error; where it is partly off every output, that part
/// is black. One output's own rectangle is read from it alone, since those of outputs with
/// different scales can overlap.
pub(super) fn read(rect: Rect) -> Result<Image, Error> {
    let mut connected = connect()?;
    let protocol = way(&connected)?;
    let qh = connected.queue.handle();
    connected.shm = Some(
        connected
            .globals
            .bind::<WlShm, _, _>(&qh, 1..=1, ())
            .map_err(|e| Error::Capture(format!("binding wl_shm: {e}")))?,
    );
    bind_outputs(&mut connected, &qh);
    sync(&mut connected)?;

    let mut canvas = Canvas::new(rect);
    let mut read_any = false;
    let mut reached: Vec<(usize, Rect)> = connected
        .state
        .outputs
        .iter()
        .enumerate()
        .filter_map(|(index, output)| Some((index, output.desktop_rect()?)))
        .filter(|(_, at)| {
            at.left < rect.right
                && at.right > rect.left
                && at.top < rect.bottom
                && at.bottom > rect.top
        })
        .collect();
    if let Some(exact) = reached.iter().copied().find(|(_, at)| *at == rect) {
        reached = vec![exact];
    }
    let bound = |e| Error::Capture(format!("binding the screen-copy protocol: {e}"));
    match protocol {
        Protocol::Ext => {
            let managers = ext::Managers {
                copy: connected.globals.bind(&qh, 1..=1, ()).map_err(bound)?,
                source: connected.globals.bind(&qh, 1..=1, ()).map_err(bound)?,
            };
            for (index, at) in reached {
                let shot = ext::read(&mut connected, &managers, index)?;
                canvas.lay(&shot, (at.left, at.top));
                read_any = true;
            }
        }
        Protocol::Wlr => {
            let manager: ZwlrScreencopyManagerV1 =
                connected.globals.bind(&qh, 1..=3, ()).map_err(bound)?;
            for (index, at) in reached {
                let shot = wlr::read(&mut connected, &manager, index)?;
                canvas.lay(&shot, (at.left, at.top));
                read_any = true;
            }
        }
        Protocol::KWin(kwin) => {
            for (index, _) in reached {
                let Some(output) = connected.state.outputs[index].rects() else {
                    continue;
                };
                let (shot, at) = kwin::read(&kwin, output, rect)?;
                canvas.lay(&shot, at);
                read_any = true;
            }
        }
    }
    if !read_any {
        return Err(Error::Capture("the rectangle is not on any output".into()));
    }
    Ok(canvas.finish())
}

/// Bind every output, and xdg-output for its logical position and size where there is one.
fn bind_outputs(connected: &mut Connected, qh: &QueueHandle<State>) {
    let xdg: Option<ZxdgOutputManagerV1> = connected.globals.bind(qh, 1..=3, ()).ok();
    let advertised: Vec<(u32, u32)> = connected.globals.contents().with_list(|list| {
        list.iter()
            .filter(|global| global.interface == WlOutput::interface().name)
            .map(|global| (global.name, global.version))
            .collect()
    });
    for (name, version) in advertised {
        let index = connected.state.outputs.len();
        let proxy =
            connected
                .globals
                .registry()
                .bind::<WlOutput, _, _>(name, version.min(4), qh, index);
        if let Some(xdg) = &xdg {
            xdg.get_xdg_output(&proxy, qh, index);
        }
        connected.state.outputs.push(Output::new(proxy));
    }
}

/// Wait until the compositor has answered everything asked so far.
fn sync(connected: &mut Connected) -> Result<(), Error> {
    connected.state.synced = false;
    let qh = connected.queue.handle();
    connected.connection.display().sync(&qh, ());
    wait(connected, |state| state.synced)
}

/// Dispatch events until `done` holds, or the read's time runs out.
fn wait(connected: &mut Connected, done: impl Fn(&State) -> bool) -> Result<(), Error> {
    loop {
        connected
            .queue
            .dispatch_pending(&mut connected.state)
            .map_err(|e| Error::Capture(format!("the compositor sent a bad event: {e}")))?;
        if done(&connected.state) {
            return Ok(());
        }
        let io = |e: WaylandError| Error::Capture(format!("talking to the compositor: {e}"));
        match connected.queue.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(io(e)),
        }
        // Events already waiting: the guard is refused until they are dispatched.
        let Some(guard) = connected.queue.prepare_read() else {
            continue;
        };
        let left = connected
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(timed_out)?;
        let timeout = Timespec {
            tv_sec: left.as_secs() as _,
            tv_nsec: left.subsec_nanos() as _,
        };
        let fd = guard.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(0) => return Err(timed_out()),
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(e) => return Err(Error::Capture(format!("waiting for the compositor: {e}"))),
        }
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(io(e)),
        }
    }
}

fn timed_out() -> Error {
    Error::Capture("the compositor did not answer in time".into())
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.synced = true;
        }
    }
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

/// Objects whose events say nothing this read needs.
macro_rules! ignore_events {
    ($($interface:ty => $event:ty),* $(,)?) => {$(
        impl Dispatch<$interface, ()> for State {
            fn event(
                _: &mut Self,
                _: &$interface,
                _: $event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

ignore_events! {
    WlShm => wl_shm::Event,
    WlShmPool => wl_shm_pool::Event,
    WlBuffer => wl_buffer::Event,
    ZxdgOutputManagerV1 => zxdg_output_manager_v1::Event,
    ExtImageCopyCaptureManagerV1 => ext_image_copy_capture_manager_v1::Event,
    ExtOutputImageCaptureSourceManagerV1 => ext_output_image_capture_source_manager_v1::Event,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offering(names: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |interface| names.contains(&interface)
    }

    #[test]
    fn ext_is_preferred_and_wlr_is_the_fallback() {
        let base = ["wl_shm", "wl_output"];
        let ext = [
            "ext_image_copy_capture_manager_v1",
            "ext_output_image_capture_source_manager_v1",
        ];
        let all: Vec<&str> = base
            .iter()
            .chain(&ext)
            .chain(&["zwlr_screencopy_manager_v1"])
            .copied()
            .collect();
        let all: &'static [&'static str] = Box::leak(all.into_boxed_slice());
        assert!(matches!(protocol(offering(all)), Ok(Protocol::Ext)));
        let wlr: &'static [&'static str] = &["wl_shm", "wl_output", "zwlr_screencopy_manager_v1"];
        assert!(matches!(protocol(offering(wlr)), Ok(Protocol::Wlr)));
    }

    #[test]
    fn a_compositor_with_neither_is_unsupported() {
        let mutter: &'static [&'static str] = &["wl_shm", "wl_output", "xdg_wm_base"];
        let Err(Error::Unsupported(why)) = protocol(offering(mutter)) else {
            panic!("expected unsupported");
        };
        assert!(why.contains("GNOME"));
    }
}
