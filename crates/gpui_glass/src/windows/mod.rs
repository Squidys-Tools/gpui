//! The glass behind a window, drawn under GPUI's content in any shape asked for.
//!
//! [`Live`] is DWM's live copy of what is behind the window, blurred and saturated by amounts we
//! choose. Where that is refused, [`Host`] is the system's host backdrop, whose blur is fixed.
//! A window can also have a [`Lens`]: a shader of this crate's, which bends what is behind it.

mod host;
mod lens;
pub use lens::{ready_petals, snapshot};
mod live;

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{E_HANDLE, HWND};
use windows::core::Error;

use self::host::{Host, HostShape};
use self::lens::{Holder, Lens};
use self::live::{Live, LiveShape};
use crate::{Bar, Kind, Outline, Petals, Place};

/// How much more saturated the glass is than the desktop behind it, as Droppy's glass borrows the
/// colour behind it rather than greying it.
const SATURATION: f32 = 1.45;

/// Whether the glass takes a new shape a frame after the window's content that asked for it.
pub const A_FRAME_BEHIND: bool = false;

enum Compositor {
    Live(Live),
    Host(Host),
}

/// The glass behind one window.
pub struct DesktopGlass {
    hwnd: HWND,
    compositor: Compositor,
    lens: Option<Lens>,
}

impl DesktopGlass {
    /// Put the glass behind the window's content. Fails where neither kind can start (before
    /// Windows 11); window-wide acrylic still works there. The compositor needn't be told where a
    /// window is (`_place`).
    pub fn new(
        window: &Window,
        kind: Kind,
        _place: Place,
        cx: &mut gpui::App,
    ) -> windows::core::Result<Self> {
        let hwnd = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut _),
            _ => return Err(Error::from_hresult(E_HANDLE)),
        };
        let compositor = match kind {
            Kind::Live => match Live::new(hwnd, cx) {
                Ok(live) => Compositor::Live(live),
                Err(e) => {
                    log::info!("live glass unavailable ({e}); host backdrop");
                    Compositor::Host(Host::new(hwnd, cx)?)
                }
            },
            Kind::Host => Compositor::Host(Host::new(hwnd, cx)?),
        };
        Ok(Self {
            hwnd,
            compositor,
            lens: None,
        })
    }

    /// Give a window that hangs from the top edge of its display, and grows to at most `reach`
    /// (logical pixels), the lens while it is open, following the screen if `live`. Without it, the
    /// compositor glass shows then too.
    pub fn with_hanging_lens(mut self, reach: (f32, f32), live: bool, cx: &mut gpui::App) -> Self {
        let shared = match &self.compositor {
            Compositor::Live(_) => live::made(cx),
            Compositor::Host(_) => None,
        };
        match Lens::new(self.hwnd, Holder::Hanging { reach }, live, shared, cx) {
            Ok(lens) => self.lens = Some(lens),
            Err(e) => log::info!("lens glass unavailable ({e})"),
        }
        self
    }

    /// Give a floating window of at most `reach` (logical pixels) the lens, only over the live
    /// glass. It follows the screen if `live`; a still reading suits only a window that
    /// never moves.
    pub fn with_floating_lens(mut self, reach: (f32, f32), live: bool, cx: &mut gpui::App) -> Self {
        let Compositor::Live(_) = &self.compositor else {
            return self;
        };
        let shared = live::made(cx);
        match Lens::new(self.hwnd, Holder::Floating { reach }, live, shared, cx) {
            Ok(lens) => self.lens = Some(lens),
            Err(e) => log::info!("floating lens glass unavailable ({e})"),
        }
        self
    }

    /// The same, of clear glass, true in the middle and bent at its rim.
    pub fn with_panel_lens(self, reach: (f32, f32), live: bool, cx: &mut gpui::App) -> Self {
        let made = self.with_floating_lens(reach, live, cx);
        if let Some(lens) = &made.lens {
            lens.be_panel();
        }
        made
    }

    pub fn has_lens(&self) -> bool {
        self.lens.is_some()
    }

    /// Whether the panel's glass can be separate petals ([`Shape::set_petals`]).
    pub fn has_petals(&self) -> bool {
        self.lens.as_ref().is_some_and(Lens::has_petals)
    }

    /// The compositor glass is behind every window that has a [`DesktopGlass`].
    pub fn is_bare(&self, _open: bool) -> bool {
        false
    }

    /// Have the lens follow the screen, or not.
    pub fn set_live_lens(&self, live: bool) {
        if let Some(lens) = &self.lens {
            lens.set_live(live);
        }
    }

    /// The handle to reshape the glass from a task; cheap to clone.
    pub fn shape(&self) -> Shape {
        Shape {
            compositor: match &self.compositor {
                Compositor::Live(live) => CompositorShape::Live(live.shape()),
                Compositor::Host(host) => CompositorShape::Host(host.shape()),
            },
            lens: self.lens.clone(),
        }
    }

    /// The handle to reshape the [`Bar`]'s glass where the lens doesn't draw it.
    pub fn capsule(&self) -> CapsuleShape {
        CapsuleShape {
            compositor: match &self.compositor {
                Compositor::Live(live) => CompositorShape::Live(live.capsule()),
                Compositor::Host(host) => CompositorShape::Host(host.capsule()),
            },
            lens: self.lens.clone(),
        }
    }
}

#[derive(Clone)]
enum CompositorShape {
    Live(LiveShape),
    Host(HostShape),
}

impl CompositorShape {
    fn set(&self, origin: (i32, i32), scale: f32, outline: Outline) {
        match self {
            CompositorShape::Live(live) => live.set(origin, scale, outline),
            CompositorShape::Host(host) => host.set(outline),
        }
    }
}

/// The handle to reshape a window's glass.
#[derive(Clone)]
pub struct Shape {
    compositor: CompositorShape,
    lens: Option<Lens>,
}

impl Shape {
    /// Draw `petals` in the panel's place, if any, from a task: drawing may move the lens's window.
    pub fn set_petals(&self, petals: Option<Petals>, cx: &mut gpui::App) {
        if let Some(lens) = self.lens.clone() {
            lens.set_petals(petals);
            cx.spawn(async move |_| lens.draw_petals()).detach();
        }
    }

    /// Shape the glass of a window whose top-left corner is at `origin` and whose size is `size`
    /// (physical screen pixels), on a monitor of `scale`. The lens takes the glass while `open`, and
    /// draws the bar's with it.
    pub fn set(
        &self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
        open: bool,
    ) {
        let lensed = open
            && outline.height > 0.0
            && self
                .lens
                .as_ref()
                .is_some_and(|lens| lens.show(origin, size, scale, outline, capsule));
        if !lensed && let Some(lens) = &self.lens {
            lens.hide();
        }
        // The lens is under the window; the compositor glass would hide it.
        let outline = if lensed && let Some(lens) = &self.lens {
            let compositor = self.compositor.clone();
            lens.stand_in(move || compositor.set(origin, scale, outline));
            Outline {
                height: 0.0,
                ..outline
            }
        } else {
            outline
        };
        self.compositor.set(origin, scale, outline);
    }

    /// The window has been raised: put its lens back under it.
    pub fn restack(&self) {
        if let Some(lens) = &self.lens {
            lens.restack();
        }
    }
}

/// The handle to reshape a [`Bar`]'s glass, after the window's.
#[derive(Clone)]
pub struct CapsuleShape {
    compositor: CompositorShape,
    lens: Option<Lens>,
}

impl CapsuleShape {
    pub fn set_capsule(&self, origin: (i32, i32), scale: f32, outline: Outline) {
        let lensed = self.lens.as_ref().is_some_and(Lens::is_up);
        let height = if lensed { 0.0 } else { outline.height };
        self.compositor
            .set(origin, scale, Outline { height, ..outline });
    }
}
