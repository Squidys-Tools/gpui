//! The same pictures from KWin, which tells of no window's changes: each is asked for in turn for
//! as long as they are watched.

use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use super::{PACE, shrink};
use crate::linux::capture::Image;
use crate::linux::kwin::KWin;

/// KWin draws each picture and reads it back between its own frames, so it gets this many times as
/// long as one took to itself before the next.
const REST: u32 = 3;

pub(super) fn run(
    mut windows: Vec<String>,
    most: (u32, u32),
    mut send: impl FnMut(&str, Image) -> bool,
    stop: &OwnedFd,
) -> Option<()> {
    let kwin = KWin::connect().ok()?;
    let mut first = true;
    while !windows.is_empty() {
        let mut watched = Vec::with_capacity(windows.len());
        for name in windows {
            let began = Instant::now();
            // A window that has closed, or asks not to be captured, isn't asked for again.
            if let Ok(reading) = kwin.window(&name) {
                let size = (reading.width, reading.height);
                let image = shrink(reading.format, size, most, |row, line| {
                    let from = row as usize * reading.stride as usize;
                    line.copy_from_slice(&reading.bytes[from..][..line.len()]);
                    Ok(())
                });
                // A minimized window may come out as nothing at all.
                if let Ok(image) = image
                    && image
                        .bgra
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| pixel[3] > 0)
                    && !send(&name, image)
                {
                    return None;
                }
                watched.push(name);
            }
            let rest = if first {
                Duration::ZERO
            } else {
                PACE.max(began.elapsed() * REST)
            };
            if stopped(stop, rest) {
                return None;
            }
        }
        windows = watched;
        first = false;
    }
    None
}

/// Whether told to stop within `rest`.
fn stopped(stop: &OwnedFd, rest: Duration) -> bool {
    let rest = Timespec {
        tv_sec: rest.as_secs() as _,
        tv_nsec: rest.subsec_nanos() as _,
    };
    let mut fds = [PollFd::new(stop, PollFlags::IN)];
    poll(&mut fds, Some(&rest)).is_ok_and(|ready| ready > 0)
}
