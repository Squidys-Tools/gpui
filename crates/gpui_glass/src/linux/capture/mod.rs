//! Reading the screen behind a window: once, as it opens. The Windows lens does the same
//! with GDI before its window shows, so what is read is the desktop with nothing of ours over it.
//!
//! Every backend returns an [`Image`] of the requested rectangle in physical screen pixels
//! (`area` makes that rectangle).

mod wayland;
mod x11;

use crate::Rect;

pub(crate) use wayland::Buffer;

use crate::linux::Error;

/// Pixels: top-down, tightly packed, 4 a pixel in B, G, R, A order. A reading of the screen has A
/// always 255, which is what the Windows lens uploads and [`crate::Gpu`] samples; a lens drawn by
/// [`crate::Gpu::render`] is premultiplied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// How the screen can be read in this session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// An X server: the root window is read directly.
    X11,
    /// A Wayland compositor with `ext-image-copy-capture-v1` or `wlr-screencopy-unstable-v1`, or KWin.
    Wayland,
}

/// One of a Wayland session's displays, where [`read`] takes it to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// As the compositor names it ("DP-1").
    pub name: String,
    /// Physical pixels of the whole desktop.
    pub area: Rect,
    pub scale: f32,
}

/// Every display of this Wayland session, each at its own scale.
pub fn displays() -> Result<Vec<Display>, Error> {
    wayland::displays()
}

/// The way to read the screen in this session, or why there is none. GNOME's compositor
/// offers no screen copy to a client without a portal prompt, so there a window keeps a tinted fill.
pub fn detect() -> Result<Backend, Error> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    let x11 = std::env::var_os("DISPLAY").is_some_and(|name| !name.is_empty());
    if wayland {
        // Under XWayland the X root shows only X clients' windows, a poor reading: a compositor
        // with no screen copy keeps the tinted fill rather than a wrong picture.
        return wayland::supported().map(|()| Backend::Wayland);
    }
    if x11 {
        return Ok(Backend::X11);
    }
    Err(Error::Unsupported(
        "neither WAYLAND_DISPLAY nor DISPLAY is set".into(),
    ))
}

/// Read `rect` (physical pixels of the whole desktop) with `backend`.
pub fn read(backend: Backend, rect: Rect) -> Result<Image, Error> {
    match backend {
        Backend::X11 => x11::read(rect),
        Backend::Wayland => wayland::read(rect),
    }
}
