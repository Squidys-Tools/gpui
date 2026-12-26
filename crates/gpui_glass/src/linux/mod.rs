//! The glass behind a window on Linux: the compositor's blur
//! where it has one ([`Blur`]), and the [`Lens`], which reads the screen once as a window opens,
//! where it can be read. A window that gets neither is drawn denser instead.

mod blur;
pub mod capture;
pub(crate) mod gpu;
mod kwin;
mod lens;
mod link;
mod subsurface;
pub mod window_pictures;

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::rc::{Rc, Weak};

use gpui::{AnyWindowHandle, AsyncApp, Window};

use self::blur::Blur;
use self::lens::Lens;
use self::link::{Link, Parent};
use crate::{Bar, Kind, Outline, Petals, Place};

/// What can go wrong reading the screen or drawing a lens. Either way the window is drawn denser.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Capture(String),
    #[error("no way to read the screen here: {0}")]
    Unsupported(String),
    #[error("{0}")]
    Gpu(String),
}

/// Whether the glass takes a new shape a frame after the window's content that asked for it, as
/// [`Shape::set`] has it wait to.
pub const A_FRAME_BEHIND: bool = true;

thread_local! {
    /// Every window's glass, to let go of as the app quits.
    static OPEN: RefCell<Vec<Weak<RefCell<Option<Panes>>>>> = const { RefCell::new(Vec::new()) };
    static CLOSES: Cell<bool> = const { Cell::new(false) };
}

/// The glass behind one window; empty once the app quits.
pub struct DesktopGlass {
    /// None on X11.
    parent: Option<Parent>,
    window: AnyWindowHandle,
    app: AsyncApp,
    panes: Rc<RefCell<Option<Panes>>>,
}

#[derive(Default)]
struct Panes {
    blur: Option<Blur>,
    lens: Option<Lens>,
    /// Where the window opens, and how far it reaches if it hangs from the top edge.
    place: Option<Place>,
    reach: (f32, f32),
    /// The lens is the window's only glass, whether it asked for one or not.
    stands_in: bool,
    /// The lens is a clear panel's.
    panel: bool,
    /// Follow the screen, which only the compositor's blur can.
    live: bool,
    /// The lens was last wanted and couldn't draw.
    failed: bool,
    /// The lens is up, and draws the bar's glass too.
    lensed: bool,
    /// Separate petals in place of the panel, and what it was last shaped to.
    petals: Option<Petals>,
    body: Option<Body>,
}

type Body = ((i32, i32), (i32, i32), f32, Outline, Bar, bool);

impl Panes {
    fn blurs(&self) -> bool {
        self.blur.as_ref().is_some_and(Blur::works)
    }

    fn bends(&self) -> bool {
        self.lens.is_some() && !(self.live && self.blurs())
    }

    fn lensed(&self, outline: Outline, open: bool) -> bool {
        outline.height > 0.0 && (open || self.stands_in) && self.bends()
    }

    fn set_body(
        &mut self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
        open: bool,
    ) {
        self.body = Some((origin, size, scale, outline, capsule, open));
        let wanted = self.lensed(outline, open);
        let (panel, petals) = (self.panel, self.petals.as_ref());
        let lensed = self.lens.as_mut().is_some_and(|lens| {
            let shown = wanted && lens.show(origin, size, scale, outline, capsule, panel, petals);
            if !shown {
                lens.hide();
            }
            shown
        });
        self.lensed = lensed;
        self.failed = wanted && !lensed;
        if let Some(blur) = &mut self.blur {
            blur.set_body(if lensed { Outline::default() } else { outline }, scale);
        }
    }

    fn set_capsule(&mut self, scale: f32, outline: Outline) {
        let lensed = self.lensed;
        if let Some(blur) = &mut self.blur {
            blur.set_capsule(if lensed { Outline::default() } else { outline }, scale);
        }
    }
}

impl DesktopGlass {
    /// Put the glass behind the window's content. It never fails here; [`Self::is_bare`] tells
    /// whether there is any.
    pub fn new(
        window: &Window,
        _kind: Kind,
        place: Place,
        cx: &mut gpui::App,
    ) -> Result<Self, Infallible> {
        let parent = Parent::of(window);
        let blur = parent.and_then(|parent| Blur::new(Link::shared(parent)?, parent));
        let made = Self {
            parent,
            window: window.window_handle(),
            app: cx.to_async(),
            panes: Rc::new(RefCell::new(Some(Panes {
                blur,
                place: Some(place),
                ..Default::default()
            }))),
        };
        OPEN.with_borrow_mut(|open| {
            open.retain(|panes| panes.strong_count() > 0);
            open.push(Rc::downgrade(&made.panes));
        });
        // The glass is on GPUI's Wayland connection, which closes as the app quits, before the
        // windows are dropped.
        if !CLOSES.replace(true) {
            cx.on_app_quit(|_| {
                let open = OPEN.take();
                for panes in open.iter().filter_map(Weak::upgrade) {
                    panes.borrow_mut().take();
                }
                async {}
            })
            .detach();
        }
        if place.still.is_some() && !made.blurs() {
            made.add_lens();
            made.with(|panes| panes.stands_in = true);
        }
        Ok(made)
    }

    fn with<R>(&self, act: impl FnOnce(&mut Panes) -> R) -> Option<R> {
        self.panes.borrow_mut().as_mut().map(act)
    }

    fn blurs(&self) -> bool {
        self.with(|panes| panes.blurs()).unwrap_or(false)
    }

    fn add_lens(&self) {
        self.with(|panes| {
            if panes.lens.is_some() {
                return;
            }
            let lens = (self.parent)
                .and_then(|parent| Some((Link::shared(parent)?, parent)))
                .ok_or_else(|| "not on Wayland".into())
                .and_then(|(link, parent)| Lens::new(link, parent, panes.place))
                .and_then(|mut lens| {
                    // Before the window is first drawn, over what it is to show.
                    if panes.place.is_some_and(|place| place.still.is_some()) {
                        lens.read_ahead()?;
                    }
                    Ok(lens)
                });
            panes.lens = (lens.inspect_err(|why| log::info!("no lens glass ({why})"))).ok();
        });
    }

    /// Give a window that hangs from the top edge of its display, and grows to at most `reach`
    /// (logical pixels), the lens while it is open, unless `live`, which only the compositor's blur
    /// can be.
    pub fn with_hanging_lens(self, reach: (f32, f32), live: bool, _cx: &mut gpui::App) -> Self {
        self.with(|panes| panes.reach = reach);
        self.add_lens();
        self.set_live_lens(live);
        self
    }

    /// The same, of clear glass, true in the middle and bent at its rim, for a panel that stays put.
    pub fn with_panel_lens(self, reach: (f32, f32), live: bool, cx: &mut gpui::App) -> Self {
        self.with(|panes| panes.panel = true);
        self.with_floating_lens(reach, live, cx)
    }

    /// A lens for a window that floats, if it stays put. Over one that moves a reading goes stale at
    /// once, so its only glass is the compositor's blur.
    pub fn with_floating_lens(self, _reach: (f32, f32), live: bool, _cx: &mut gpui::App) -> Self {
        self.set_live_lens(live);
        if !live {
            self.add_lens();
        }
        self
    }

    /// Whether the lens shows when the glass is next open.
    pub fn has_lens(&self) -> bool {
        self.with(|panes| panes.bends()).unwrap_or(false)
    }

    /// Whether the panel's glass can be separate petals ([`Shape::set_petals`]).
    pub fn has_petals(&self) -> bool {
        (self.with(|panes| panes.panel && panes.bends() && !panes.failed)).unwrap_or(false)
    }

    /// Whether nothing softens what is behind the window, which is drawn denser then.
    pub fn is_bare(&self, open: bool) -> bool {
        (self.with(|panes| !panes.blurs() && !(panes.bends() && (open || panes.stands_in))))
            .unwrap_or(true)
    }

    /// Have the glass follow the screen, or not.
    pub fn set_live_lens(&self, live: bool) {
        self.with(|panes| panes.live = live);
    }

    /// The handle to reshape the glass from a task; cheap to clone.
    pub fn shape(&self) -> Shape {
        Shape {
            window: self.window,
            app: self.app.clone(),
            panes: self.panes.clone(),
        }
    }

    /// The [`Bar`]'s: the same handle, reshaped with [`Shape::set_capsule`].
    pub fn capsule(&self) -> CapsuleShape {
        Shape {
            window: self.window,
            app: self.app.clone(),
            panes: self.panes.clone(),
        }
    }
}

/// The handle to reshape a [`Bar`]'s glass, after the window's.
pub type CapsuleShape = Shape;

/// The handle to reshape a window's glass from a task.
#[derive(Clone)]
pub struct Shape {
    window: AnyWindowHandle,
    app: AsyncApp,
    panes: Rc<RefCell<Option<Panes>>>,
}

impl Shape {
    /// Shape the glass of a window of `size` at `origin` (physical pixels) on a monitor of
    /// `scale`. The lens takes the glass from the blur while `open`, and the bar's with it.
    ///
    /// What is behind is read now, but the glass changes in the window's next frame, just before
    /// it is drawn: both then reach the screen in one commit, at one size.
    pub fn set(
        &self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
        open: bool,
    ) {
        if let Some(panes) = self.panes.borrow_mut().as_mut()
            && panes.lensed(outline, open)
            && let Some(lens) = &mut panes.lens
        {
            lens.read_behind(panes.reach, scale, outline);
        }
        self.next_frame(move |panes| {
            panes.set_body(origin, size, scale, outline, capsule, open);
        });
    }

    /// Draw `petals` in the panel's place, if any.
    pub fn set_petals(&self, petals: Option<Petals>, _cx: &mut gpui::App) {
        self.next_frame(move |panes| {
            panes.petals = petals;
            if let Some((origin, size, scale, outline, capsule, open)) = panes.body {
                panes.set_body(origin, size, scale, outline, capsule, open);
            }
        });
    }

    /// Shape the [`Bar`]'s glass, after the window's.
    pub fn set_capsule(&self, _origin: (i32, i32), scale: f32, outline: Outline) {
        self.next_frame(move |panes| panes.set_capsule(scale, outline));
    }

    fn next_frame(&self, change: impl FnOnce(&mut Panes) + 'static) {
        let panes = self.panes.clone();
        let handle = self.window;
        let mut cx = self.app.clone();
        // On a later turn, so that it never re-enters GPUI in the middle of an update.
        self.app
            .foreground_executor()
            .spawn(async move {
                // The window may have closed since.
                handle
                    .update(&mut cx, |_, window, _| {
                        window.on_next_frame(move |window, _| {
                            if let Some(panes) = panes.borrow_mut().as_mut() {
                                change(panes);
                                window.refresh();
                            }
                        });
                    })
                    .ok();
            })
            .detach();
    }

    /// The subsurface stays under its window by itself.
    pub fn restack(&self) {}
}
