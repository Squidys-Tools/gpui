//! KWin's screenshots over D-Bus (`org.kde.KWin.ScreenShot2`), which stand in for the Wayland
//! screen-copy protocols it has none of. Before Plasma 6.8 KWin answers only a program whose
//! desktop file asks for them, by the path of its executable.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::sync::Mutex;
use std::time::Duration;

use crate::Rect;
use rustix::pipe::{PipeFlags, pipe_with};
use serde::Serialize;
use wayland_client::protocol::wl_shm::Format;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{DynamicType, Fd, OwnedValue, Value};

use crate::linux::Error;

const NAME: &str = "org.kde.KWin.ScreenShot2";
const PATH: &str = "/org/kde/KWin/ScreenShot2";

/// A picture takes KWin a few milliseconds; this is for one that stops answering.
const TIMEOUT: Duration = Duration::from_secs(3);

/// Kept once KWin has answered it.
static ANSWERED: Mutex<Option<KWin>> = Mutex::new(None);

#[derive(Clone)]
pub(crate) struct KWin(Connection);

/// Rows of `stride` bytes, 4 bytes a pixel.
pub(crate) struct Reading {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bytes: Vec<u8>,
}

impl KWin {
    /// KWin, if it is running and lets this app take pictures.
    pub(super) fn connect() -> Result<Self, Error> {
        let mut answered = ANSWERED.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(kwin) = &*answered {
            return Ok(kwin.clone());
        }
        let connection = Builder::session()
            .and_then(|bus| bus.method_timeout(TIMEOUT).build())
            .map_err(|why| Error::Capture(format!("no session bus: {why}")))?;
        let kwin = Self(connection);
        let pixel = Rect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        };
        kwin.area(pixel)?;
        *answered = Some(kwin.clone());
        Ok(kwin)
    }

    /// `rect` of the desktop, in logical pixels, without the cursor or this app's windows, at the
    /// scale of the output with the highest.
    pub(super) fn area(&self, rect: Rect) -> Result<Reading, Error> {
        let options = HashMap::from([("native-resolution", Value::from(true))]);
        let side = |from: i32, to: i32| (to - from).max(0) as u32;
        let (width, height) = (side(rect.left, rect.right), side(rect.top, rect.bottom));
        self.take("CaptureArea", |pipe| {
            (rect.left, rect.top, width, height, options, pipe)
        })
    }

    /// The window KWin calls `uuid`, with its title bar.
    pub(super) fn window(&self, uuid: &str) -> Result<Reading, Error> {
        let options = HashMap::from([
            ("include-decoration", Value::from(true)),
            ("include-shadow", Value::from(false)),
        ]);
        self.take("CaptureWindow", |pipe| (uuid, options, pipe))
    }

    fn take<'a, Body: Serialize + DynamicType>(
        &self,
        method: &str,
        body: impl FnOnce(Fd<'a>) -> Body,
    ) -> Result<Reading, Error> {
        let failed =
            |why: &dyn std::fmt::Display| Error::Capture(format!("KWin's {method}: {why}"));
        let (from, into) = pipe_with(PipeFlags::CLOEXEC).map_err(|why| failed(&why))?;
        // The message, and with it this end of the pipe, is dropped once sent: KWin's own is then
        // the last, and its closing ends the read.
        let reply = (self.0)
            .call_method(Some(NAME), PATH, Some(NAME), method, &body(into.into()))
            .map_err(|why| failed(&why))?;
        let results: HashMap<String, OwnedValue> =
            (reply.body().deserialize()).map_err(|why| failed(&why))?;
        read(&results, File::from(from)).map_err(|why| failed(&why))
    }
}

fn read(results: &HashMap<String, OwnedValue>, mut pipe: impl Read) -> io::Result<Reading> {
    let invalid = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
    let number = |name: &str| {
        (results.get(name))
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| invalid(format!("no {name}")))
    };
    let (width, height, stride) = (number("width")?, number("height")?, number("stride")?);
    // QImage::Format, whose 32-bit words are little endian as wl_shm's are.
    let format = match number("format")? {
        4 => Format::Xrgb8888,
        5 | 6 => Format::Argb8888,
        16 => Format::Xbgr8888,
        17 | 18 => Format::Abgr8888,
        other => return Err(invalid(format!("picture format {other} is not read"))),
    };
    if width == 0 || height == 0 || u64::from(stride) < u64::from(width) * 4 {
        return Err(invalid(format!(
            "a {width}x{height} picture, stride {stride}"
        )));
    }
    let mut bytes = vec![0; stride as usize * height as usize];
    pipe.read_exact(&mut bytes)?;
    Ok(Reading {
        format,
        width,
        height,
        stride,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results(format: u32, width: u32, height: u32, stride: u32) -> HashMap<String, OwnedValue> {
        [
            ("format", format),
            ("width", width),
            ("height", height),
            ("stride", stride),
        ]
        .map(|(name, value)| (name.to_owned(), OwnedValue::from(value)))
        .into()
    }

    #[test]
    fn a_picture_is_read_whole_in_the_format_it_says() {
        let bytes = [7; 24];
        let reading = read(&results(18, 2, 2, 12), &bytes[..]).unwrap();
        assert_eq!((reading.width, reading.height, reading.stride), (2, 2, 12));
        assert_eq!(reading.format, Format::Abgr8888);
        assert_eq!(reading.bytes, bytes);
    }

    #[test]
    fn a_picture_that_makes_no_sense_or_ends_early_is_refused() {
        let bytes = [7; 24];
        assert!(read(&results(18, 2, 2, 4), &bytes[..]).is_err());
        assert!(read(&results(18, 0, 2, 12), &bytes[..]).is_err());
        assert!(read(&results(3, 2, 2, 12), &bytes[..]).is_err());
        assert!(read(&results(18, 2, 2, 12), &bytes[..23]).is_err());
        assert!(read(&HashMap::new(), &bytes[..]).is_err());
    }
}
